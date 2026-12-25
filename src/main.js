const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const stage = document.getElementById('stage');
const pageWrap = document.getElementById('page-wrap');
const img = document.getElementById('page-img');
const textHost = document.getElementById('text-layer-host');
const hlHost = document.getElementById('hl-layer-host');
const ribbon = document.getElementById('ribbon');
const pgIndicator = document.getElementById('pg-indicator');
const pgEdit = document.getElementById('pg-edit');
const pgInput = document.getElementById('pg-input');
const pgTotal = document.getElementById('pg-total');
const zoomPct = document.getElementById('zoom-pct');
const zoomEdit = document.getElementById('zoom-edit');
const zoomInput = document.getElementById('zoom-input');
const docTitle = document.getElementById('doc-title');
const prevBtn = document.getElementById('prev');
const nextBtn = document.getElementById('next');
const zoomOutBtn = document.getElementById('zoom-out');
const zoomInBtn = document.getElementById('zoom-in');
const fitWidthBtn = document.getElementById('fit-width');
const fitPageBtn = document.getElementById('fit-page');
const openBtn = document.getElementById('open-file');
const themeToggle = document.getElementById('theme-toggle');
const motionToggle = document.getElementById('motion-toggle');
const bmToggle = document.getElementById('bm-toggle');
const drawerToggle = document.getElementById('drawer-toggle');
const shareBtn = document.getElementById('share-btn');
const drawer = document.getElementById('drawer');
const drawerList = document.getElementById('drawer-list');
const drawerEmpty = document.getElementById('drawer-empty');
const notice = document.getElementById('scanned-notice');
const dismissNoticeBtn = document.getElementById('dismiss-notice');
const selPopup = document.getElementById('sel-popup');
const hlPopup = document.getElementById('hl-popup');
const hlRemoveBtn = document.getElementById('hl-remove');
const pwModal = document.getElementById('password-modal');
const pwSub = document.getElementById('pw-sub');
const pwInput = document.getElementById('pw-input');
const pwOk = document.getElementById('pw-ok');
const pwCancel = document.getElementById('pw-cancel');
const shelf = document.getElementById('shelf');
const shelfGrid = document.getElementById('shelf-grid');
const shelfEmpty = document.getElementById('shelf-empty');
const shelfMenu = document.getElementById('shelf-menu');
const shelfMenuOpen = document.getElementById('shelf-menu-open');
const shelfMenuShare = document.getElementById('shelf-menu-share');
const shelfMenuHint = document.getElementById('shelf-menu-hint');
const logo = document.getElementById('logo');
const sampleBookBtn = document.getElementById('sample-book');
const toolbar = document.getElementById('toolbar');
const settingsBtn = document.getElementById('settings-btn');
const settingsModal = document.getElementById('settings-modal');
const settingsClose = document.getElementById('settings-close');
const noticesLink = document.getElementById('third-party-licenses');
const licensesModal = document.getElementById('licenses-modal');
const licensesText = document.getElementById('licenses-text');
const licensesClose = document.getElementById('licenses-close');
const lamp = document.getElementById('lamp');
const rain = document.getElementById('rain');

// --- Reader state (mirrors what gets persisted per document) ---
let doc = null; // DocInfo from the backend
let pageIndex = 0;
let zoomMode = 'fitPage'; // 'fitPage' | 'fitWidth' | 'custom'
let zoomScale = 1.0; // custom-mode CSS scale
let viewMode = 'single'; // 'single' | 'spread' — global app setting
let pageFlip = null; // St.PageFlip instance in spread mode
let pageEls = []; // spread .fpage divs, lazily filled around the spread
let bookPageW = 0; // reference sheet size: the flip engine cannot vary it
let bookPageH = 0;
let sp = null; // one-page slide state { cur, nxt, anim }
let spGrab = null; // active slide-drag gesture
let spSettleTimer = null; // pending slide/abort completion timeout
let objectUrl = null;
let requestId = 0; // stale-response guard: latest request wins
let textRequestId = 0;
let currentTextPage = null; // TextPageInfo for the displayed page
let scannedDismissed = false; // per current document
let pendingRetry = null; // re-issues the pending open (same token/id) after a password error
let bookmarks = new Map(); // page -> { color, label, caption }
let highlights = []; // [{ id, page, color, quads, text }]
let pendingHighlightId = null; // highlight awaiting remove confirmation
let motionMode = 'full'; // 'full' | 'reduced' | 'off'
let shelfDocs = new Map(); // book button -> RecentDocInfo from renderShelf
let shelfMenuDoc = null; // book the open shelf menu acts on

const paperwrap = document.getElementById('paperwrap');
const flipHost = document.getElementById('flipbook');
const flipRibbon = document.getElementById('flip-ribbon');
const viewToggle = document.getElementById('view-toggle');
const spA = document.getElementById('sp-a');
const spB = document.getElementById('sp-b');

const ZOOM_MIN = 0.25;
const ZOOM_MAX = 4.0;
const clampZoom = (s) => Math.min(Math.max(s, ZOOM_MIN), ZOOM_MAX);
const BM_COLORS = ['lavender', 'teal', 'sage', 'rose'];

// Size of a page in points as displayed (post-/Rotate). A backend without
// pageSizes, or a failed lookup, falls back to the first page — the old
// single-frame behaviour — rather than breaking layout.
function pageSize(index = pageIndex) {
  const size = doc?.pageSizes?.[index];
  const valid =
    size &&
    Number.isFinite(size[0]) &&
    Number.isFinite(size[1]) &&
    size[0] > 0 &&
    size[1] > 0;
  return valid ? size : [doc.pageWidth, doc.pageHeight];
}

// Fit scale for a page of `w × h` points. Fit modes follow the page being
// displayed: documents with mixed page sizes are why the frame and the fit
// were computed from two different pages before.
function fitScale(w, h, pagesWide) {
  const pad = 48;
  const rect = stage.getBoundingClientRect();
  const availW = Math.max(rect.width - pad * 2, 50);
  const availH = Math.max(rect.height - pad * 2, 50);
  const fitW = availW / (w * pagesWide);
  const fitH = availH / h;
  return zoomMode === 'fitWidth' ? fitW : Math.min(fitW, fitH);
}

function cssScale(index = pageIndex) {
  if (zoomMode === 'custom') return clampZoom(zoomScale);
  // The flip engine lays every leaf out at one fixed size (see
  // buildFlipbook), so the book's fit comes from its reference page once,
  // not from whichever spread happens to be showing.
  if (viewMode === 'spread') return fitScale(doc.pageWidth, doc.pageHeight, 2);
  const [w, h] = pageSize(index);
  return fitScale(w, h, 1);
}

async function showPage(index) {
  if (!doc) return;
  pageIndex = Math.max(0, Math.min(index, doc.pageCount - 1));
  const my = ++requestId;
  try {
    // Render at devicePixelRatio for crisp pixels; the engine snaps the scale
    // to 5% buckets for caching, the display size stays exact.
    const scale = cssScale() * (window.devicePixelRatio || 1);
    const bytes = await invoke('render_page', { index: pageIndex, scale });
    if (my !== requestId) return; // superseded by a newer request
    // Raw IPC payloads arrive as a plain number Array on the brownfield
    // (postMessage) channel used by release builds — Blob() would stringify
    // it. Uint8Array() coercion is a no-op copy when bytes arrive raw (dev).
    const blob = new Blob([new Uint8Array(bytes)], { type: 'image/png' });
    if (objectUrl) URL.revokeObjectURL(objectUrl);
    objectUrl = URL.createObjectURL(blob);
    const css = cssScale();
    img.src = objectUrl;
    // img keeps showing the OLD frame until the new blob decodes — without
    // awaiting decode, slide finalization swaps in a stale frame for a
    // beat (the "millisecond of previous page" flicker). decode() resolves
    // once pixels are ready; errors fall through to the status line.
    try { await img.decode(); } catch { /* decode failures surface via status */ }
    // A zoom/fit settle while the blob decoded starts a newer request; this
    // one's layout, text layer and prefetch would now be stale.
    if (my !== requestId) return; // settled or superseded while decoding
    // the wrap owns this page's size; the img fills it (slide stage)
    const [pageW, pageH] = pageSize();
    pageWrap.style.width = `${Math.round(pageW * css)}px`;
    pageWrap.style.height = `${Math.round(pageH * css)}px`;
    pageWrap.hidden = false;
    updateChrome();
    updateRibbon(false);
    persistState();
    hideSelPopup();
    hideHlPopup();
    loadTextLayer(pageIndex);
    spPrefetch();
  } catch (err) {
    if (my === requestId) showToast(String(err), { sticky: true });
  }
}

// --- Shared layer geometry ---
// Lines and highlight quads live in unrotated page space; each layer is an
// unrotated-sized box centered on the (displayed) page and rotated as a
// whole to match the bitmap. Returns null dims when no text page is loaded.
function layerFrame() {
  const tp = currentTextPage;
  if (!tp) return null;
  const css = cssScale();
  const dispW = tp.pageWidth * css;
  const dispH = tp.pageHeight * css;
  const swap = tp.rotationDeg === 90 || tp.rotationDeg === 270;
  const unrotW = (swap ? tp.pageHeight : tp.pageWidth) * css;
  const unrotH = (swap ? tp.pageWidth : tp.pageHeight) * css;
  return { css, dispW, dispH, unrotW, unrotH, rot: tp.rotationDeg };
}

function makeLayer(frame) {
  const layer = document.createElement('div');
  layer.style.position = 'absolute';
  layer.style.width = `${frame.unrotW}px`;
  layer.style.height = `${frame.unrotH}px`;
  layer.style.left = `${(frame.dispW - frame.unrotW) / 2}px`;
  layer.style.top = `${(frame.dispH - frame.unrotH) / 2}px`;
  if (frame.rot) layer.style.transform = `rotate(${frame.rot}deg)`;
  return layer;
}

// --- Text layer (selection overlay) ---

async function loadTextLayer(index) {
  const my = ++textRequestId;
  textHost.innerHTML = '';
  hlHost.innerHTML = '';
  currentTextPage = null;
  let tp;
  try {
    tp = await invoke('get_text_page', { index });
  } catch {
    return; // selection is best-effort; rendering already succeeded
  }
  if (my !== textRequestId || !doc) return;
  currentTextPage = tp;
  buildTextLayer(tp);
  renderHighlights();
  notice.hidden = tp.charCount !== 0 || scannedDismissed;
}

function buildTextLayer(tp) {
  textHost.innerHTML = '';
  if (!tp.lines.length) return;
  const frame = layerFrame();
  if (!frame) return;
  const { css, unrotH } = frame;

  const layer = makeLayer(frame);
  layer.className = 'text-layer';

  const frag = document.createDocumentFragment();
  const spans = [];
  for (const l of tp.lines) {
    const s = document.createElement('span');
    s.textContent = l.text;
    s.style.left = `${l.x * css}px`;
    s.style.top = `${(unrotH / css - l.y - l.height) * css}px`;
    s.style.fontSize = `${l.fontSize * css}px`;
    frag.appendChild(s);
    spans.push([s, l]);
  }
  layer.appendChild(frag);
  textHost.appendChild(layer);

  // The overlay uses a generic font whose metrics differ from the PDF's
  // embedded font; stretch each span's invisible text so it exactly covers
  // the real line box and selection aligns with the glyphs underneath.
  for (const [s, l] of spans) {
    const natural = s.offsetWidth;
    const target = l.width * css;
    if (natural > 0 && target > 0) {
      const sx = target / natural;
      const rotate = l.angleDeg ? `rotate(${l.angleDeg}deg) ` : '';
      if (Math.abs(sx - 1) > 0.02 || rotate) {
        s.style.transform = `${rotate}scaleX(${sx.toFixed(3)})`;
      }
    }
  }
}

// --- Highlights ---

function renderHighlights() {
  hlHost.innerHTML = '';
  const frame = layerFrame();
  if (!frame) return;
  const { css } = frame;
  const layer = makeLayer(frame);
  layer.className = 'hl-layer';
  for (const h of highlights) {
    if (h.page !== pageIndex) continue;
    for (const [x, y, w, hh] of h.quads) {
      const d = document.createElement('div');
      d.className = `hl hl-${h.color}`;
      d.dataset.hlId = h.id;
      d.style.left = `${x * css}px`;
      d.style.top = `${y * css}px`;
      d.style.width = `${w * css}px`;
      d.style.height = `${hh * css}px`;
      layer.appendChild(d);
    }
  }
  hlHost.appendChild(layer);
}

// Selection rects are in screen space; map each corner back through the
// layer's inverse rotation into unrotated layer space, normalized to page
// points with a top-left y-down origin (the layer's own space).
function selectionQuads(range) {
  const frame = layerFrame();
  if (!frame) return [];
  const layerEl = textHost.querySelector('.text-layer');
  if (!layerEl) return [];
  const layerRect = layerEl.getBoundingClientRect();
  const cx = layerRect.left + layerRect.width / 2;
  const cy = layerRect.top + layerRect.height / 2;
  const { css, unrotW, unrotH, rot } = frame;

  return [...range.getClientRects()]
    .filter((r) => r.width > 0 && r.height > 0)
    .map((r) => {
      const pts = [
        [r.left, r.top],
        [r.right, r.top],
        [r.left, r.bottom],
        [r.right, r.bottom],
      ].map(([sx, sy]) => {
        const dx = sx - cx;
        const dy = sy - cy;
        let lx, ly;
        switch (rot) {
          case 90: [lx, ly] = [dy, -dx]; break;
          case 180: [lx, ly] = [-dx, -dy]; break;
          case 270: [lx, ly] = [-dy, dx]; break;
          default: [lx, ly] = [dx, dy];
        }
        return [unrotW / 2 + lx, unrotH / 2 + ly];
      });
      const xs = pts.map((p) => p[0]);
      const ys = pts.map((p) => p[1]);
      const x0 = Math.min(...xs) / css;
      const y0 = Math.min(...ys) / css;
      return [x0, y0, (Math.max(...xs) - Math.min(...xs)) / css, (Math.max(...ys) - Math.min(...ys)) / css];
    });
}

function hideSelPopup() {
  selPopup.hidden = true;
}

function showSelPopup() {
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || !doc || !currentTextPage) return;
  const range = sel.getRangeAt(0);
  if (!textHost.contains(range.commonAncestorContainer)) return;
  const rects = range.getClientRects();
  if (!rects.length) return;
  const last = rects[rects.length - 1];
  selPopup.hidden = false;
  const pw = selPopup.offsetWidth;
  const x = Math.min(Math.max(last.left + last.width / 2 - pw / 2, 8), window.innerWidth - pw - 8);
  const y = last.top > 90 ? last.top - selPopup.offsetHeight - 8 : last.bottom + 8;
  selPopup.style.left = `${x}px`;
  selPopup.style.top = `${y}px`;
}

document.addEventListener('selectionchange', () => {
  const sel = window.getSelection();
  if (sel && !sel.isCollapsed && textHost.contains(sel.anchorNode)) {
    showSelPopup();
  } else {
    hideSelPopup();
  }
});

document.addEventListener('mousedown', (e) => {
  if (!selPopup.contains(e.target)) hideSelPopup();
  if (!hlPopup.contains(e.target) && !e.target.classList?.contains('hl')) hideHlPopup();
});

for (const swatch of selPopup.querySelectorAll('.swatch[data-color]')) {
  swatch.addEventListener('click', async () => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || !doc) return;
    const range = sel.getRangeAt(0);
    const quads = selectionQuads(range);
    const text = sel.toString().trim();
    if (!quads.length || !text) return;
    try {
      await invoke('add_highlight', {
        page: pageIndex,
        color: swatch.dataset.color,
        quads,
        text,
      });
      highlights = await invoke('list_highlights');
      renderHighlights();
    } catch (err) {
      showToast(String(err), { sticky: true });
    }
    sel.removeAllRanges();
    hideSelPopup();
  });
}

document.getElementById('sel-clear').addEventListener('click', () => {
  window.getSelection()?.removeAllRanges();
  hideSelPopup();
});

function hideHlPopup() {
  hlPopup.hidden = true;
  pendingHighlightId = null;
}

// Click (not drag) on a highlight offers removal.
hlHost.addEventListener('click', (e) => {
  const hlEl = e.target.closest('.hl');
  if (!hlEl) return;
  pendingHighlightId = Number(hlEl.dataset.hlId);
  const r = hlEl.getBoundingClientRect();
  hlPopup.hidden = false;
  hlPopup.style.left = `${Math.min(r.left, window.innerWidth - 140)}px`;
  hlPopup.style.top = `${r.bottom + 6}px`;
});

hlRemoveBtn.addEventListener('click', async () => {
  if (pendingHighlightId == null) return;
  try {
    await invoke('remove_highlight', { id: pendingHighlightId });
    highlights = await invoke('list_highlights');
    renderHighlights();
  } catch (err) {
    showToast(String(err), { sticky: true });
  }
  hideHlPopup();
});

// --- Ribbon bookmark ---

function updateRibbon(animate) {
  const bm = bookmarks.get(pageIndex);
  const wasVisible = !ribbon.hidden;
  if (bm) {
    ribbon.dataset.color = bm.color;
    ribbon.hidden = false;
    if (animate && !wasVisible) {
      ribbon.classList.remove('place');
      void ribbon.offsetWidth; // restart animation
      ribbon.classList.add('place');
    }
  } else if (wasVisible) {
    if (animate && motionMode !== 'off') {
      ribbon.classList.add('remove');
      setTimeout(() => {
        ribbon.classList.remove('remove');
        if (!bookmarks.has(pageIndex)) ribbon.hidden = true;
      }, motionMode === 'reduced' ? 70 : 130);
    } else {
      ribbon.hidden = true;
    }
  }
  bmToggle.classList.toggle('bookmarked', Boolean(bm));
}

bmToggle.addEventListener('click', async () => {
  if (!doc) return;
  try {
    await invoke('toggle_bookmark', { page: pageIndex });
    await refreshBookmarks();
    refreshRibbon(true);
    renderDrawer();
  } catch (err) {
    showToast(String(err), { sticky: true });
  }
});

async function refreshBookmarks() {
  if (!doc) return;
  const list = await invoke('list_bookmarks');
  bookmarks = new Map(list.map((b) => [b.page, b]));
}

// --- Bookmark drawer ---

function renderDrawer() {
  drawerList.innerHTML = '';
  const list = [...bookmarks.values()].sort((a, b) => a.page - b.page);
  drawerEmpty.hidden = list.length > 0;
  for (const bm of list) {
    const entry = document.createElement('div');
    entry.className = 'bm-entry';

    const chip = document.createElement('button');
    chip.className = 'bm-chip';
    chip.title = 'Cycle color';
    chip.innerHTML =
      '<svg viewBox="0 0 12 20" shape-rendering="crispEdges"><path d="M0 0h12v20l-6-5-6 5z"/></svg>';
    chip.style.color = `var(--${bm.color})`;
    chip.querySelector('path').style.fill = 'currentColor';
    chip.addEventListener('click', async (e) => {
      e.stopPropagation();
      const next = BM_COLORS[(BM_COLORS.indexOf(bm.color) + 1) % BM_COLORS.length];
      await invoke('set_bookmark_color', { page: bm.page, color: next });
      await refreshBookmarks();
      refreshRibbon(false);
      renderDrawer();
    });

    const pg = document.createElement('span');
    pg.className = 'bm-pg';
    pg.textContent = `PG ${bm.page + 1}`;

    const cap = document.createElement('span');
    cap.className = 'bm-cap' + (bm.label ? ' has-label' : '');
    cap.textContent = bm.label || bm.caption || '—';
    cap.title = 'Double-click to edit label';
    cap.addEventListener('dblclick', (e) => {
      e.stopPropagation();
      const input = document.createElement('input');
      input.className = 'bm-label-input';
      input.value = bm.label || '';
      input.placeholder = 'Label…';
      cap.replaceWith(input);
      input.focus();
      input.select();
      const commit = async () => {
        const label = input.value.trim();
        await invoke('set_bookmark_label', { page: bm.page, label: label || null });
        await refreshBookmarks();
        renderDrawer();
      };
      input.addEventListener('keydown', (ev) => {
        if (ev.key === 'Enter') commit();
        if (ev.key === 'Escape') renderDrawer();
        ev.stopPropagation();
      });
      input.addEventListener('blur', commit);
    });

    const del = document.createElement('button');
    del.className = 'bm-del';
    del.title = 'Remove bookmark';
    del.textContent = '×';
    del.addEventListener('click', async (e) => {
      e.stopPropagation();
      await invoke('toggle_bookmark', { page: bm.page });
      await refreshBookmarks();
      refreshRibbon(false);
      renderDrawer();
    });

    entry.addEventListener('click', () => gotoPageAnimated(bm.page));

    entry.append(chip, pg, cap, del);
    drawerList.appendChild(entry);
  }
}

drawerToggle.addEventListener('click', () => {
  drawer.hidden = !drawer.hidden;
  if (!drawer.hidden) renderDrawer();
});

// --- Views: shelf ↔ reader ---

function showShelf() {
  stage.hidden = true;
  toolbar.hidden = true;
  shelf.hidden = false;
  logo.disabled = true;
  docTitle.textContent = '—';
  renderShelf();
}

function showReader() {
  closeShelfMenu();
  shelf.hidden = true;
  stage.hidden = false;
  toolbar.hidden = false;
  logo.disabled = false;
  pokeToolbar();
}

logo.addEventListener('click', () => {
  if (!logo.disabled) showShelf();
});

// Footer auto-hides after 2.5 s of reading; any pointer/key activity brings
// it back. Never hides while an input, drawer, or popup is open, or while
// the pointer rests on it.
let toolbarTimer = null;

function pokeToolbar() {
  if (toolbar.hidden) return;
  toolbar.classList.remove('faded');
  clearTimeout(toolbarTimer);
  toolbarTimer = setTimeout(() => {
    const busy =
      !pgEdit.hidden ||
      !zoomEdit.hidden ||
      !drawer.hidden ||
      !selPopup.hidden ||
      !hlPopup.hidden;
    if (!busy && !toolbar.matches(':hover')) toolbar.classList.add('faded');
  }, 2500);
}

stage.addEventListener('mousemove', pokeToolbar);
window.addEventListener('keydown', pokeToolbar);
stage.addEventListener('wheel', pokeToolbar, { passive: true });

// Mockup's pastel spine palette (fixed hexes, theme-independent).
const SPINE_COLORS = ['#7fa3a0', '#9388b3', '#8fae93', '#b08a9a', '#7e93a8', '#96a888', '#7d8fb0'];

// Hash-picked per book, but never the same as the previous book on the shelf.
function spineColor(id, avoid) {
  let h = 0;
  for (const c of id) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  let idx = h % SPINE_COLORS.length;
  while (SPINE_COLORS[idx] === avoid) idx = (idx + 1) % SPINE_COLORS.length;
  return SPINE_COLORS[idx];
}

// Vertical titles wrap into ~3 columns; truncate with an ellipsis past that.
function truncateSpine(name, heightPx) {
  const rows = Math.floor((heightPx - 26) / 13); // 10px font × 1.3 line-height
  const budget = Math.max(4, rows * 3);
  return name.length > budget ? `${name.slice(0, budget - 1)}…` : name;
}

// Removals the visible toast can undo. Removing several books in a row keeps
// one toast whose UNDO brings all of them back; any other toast ends the batch.
let undoBatch = [];

async function removeFromShelf(button, id, name) {
  // A double click must not remove twice: the second call would fail and its
  // error would replace the UNDO.
  if (button.disabled) return;
  button.disabled = true;
  try {
    await invoke('remove_document', { id });
  } catch (err) {
    button.disabled = false;
    showToast(String(err), { sticky: true });
    return;
  }
  const batch = [...undoBatch, id];
  const text = batch.length === 1
    ? `${name} removed from shelf`
    : `${batch.length} books removed from shelf`;
  showToast(text, { sticky: true, action: { label: 'UNDO', fn: () => undoRemovals(batch) } });
  undoBatch = batch;
  renderShelf();
}

async function undoRemovals(ids) {
  for (const id of ids) {
    try {
      await invoke('restore_document', { id });
    } catch (err) {
      showToast(String(err), { sticky: true });
    }
  }
  renderShelf();
}

let shelfRequest = 0;

async function renderShelf() {
  const my = ++shelfRequest;
  let recents = [];
  try {
    recents = await invoke('list_recent_documents');
  } catch (err) {
    showToast(String(err), { sticky: true });
  }
  // Clear only once the list is here: two overlapping renders would otherwise
  // both append and show every book twice.
  if (my !== shelfRequest) return;
  shelfGrid.innerHTML = '';
  shelfDocs = new Map();
  shelfEmpty.hidden = recents.length > 0;
  let prevColor = null;
  for (const d of recents) {
    const book = document.createElement('button');
    book.className = 'book' + (d.exists ? '' : ' missing');
    const color = spineColor(d.id, prevColor);
    prevColor = color;
    book.style.setProperty('--spine-color', color);
    // mockup heights vary 142–168px per book; derive deterministically
    let h = 0;
    for (const c of d.id) h = (h * 31 + c.charCodeAt(0)) >>> 0;
    const heightPx = 142 + (h % 27);
    book.style.height = `${heightPx}px`;
    // The shelf entry carries no path (library id + display name only).
    book.title = d.exists ? d.fileName : `${d.fileName} (file not found — moved or deleted)`;

    const name = d.fileName.replace(/\.pdf$/i, '');
    const title = document.createElement('span');
    title.className = 'spine-title px';
    title.textContent = truncateSpine(name, heightPx);

    const prog = document.createElement('span');
    prog.className = 'prog';
    const bar = document.createElement('i');
    bar.style.width = `${Math.round(((d.lastPage + 1) / d.pageCount) * 100)}%`;
    prog.appendChild(bar);

    book.append(title, prog);
    if (d.bookmarkCount > 0) {
      const tab = document.createElement('span');
      tab.className = 'bm-tab';
      if (d.bookmarkColor) tab.style.background = `var(--${d.bookmarkColor})`;
      tab.title = `${d.bookmarkCount} bookmark${d.bookmarkCount > 1 ? 's' : ''}`;
      book.appendChild(tab);
    }
    book.addEventListener('click', () => openRecent(d));
    shelfDocs.set(book, d);
    // The × is a SIBLING of the book button, not a child: nested <button>s
    // are invalid HTML and screen readers would read it as part of the
    // book's name. The backend keeps the undo payload; the page has only ids.
    const wrap = document.createElement('div');
    wrap.className = 'book-wrap';
    wrap.appendChild(book);
    const rm = document.createElement('button');
    rm.className = 'book-rm';
    rm.textContent = '×';
    rm.title = 'Remove from shelf';
    rm.setAttribute('aria-label', `Remove ${name} from shelf`);
    rm.addEventListener('click', () => removeFromShelf(rm, d.id, name));
    wrap.appendChild(rm);
    shelfGrid.appendChild(wrap);
  }
  // Mockup's "+" tile — the shelf's own open affordance.
  const add = document.createElement('button');
  add.className = 'addbook';
  add.textContent = '+';
  add.title = 'Open PDF…';
  add.addEventListener('click', () => openBtn.click());
  shelfGrid.appendChild(add);
}

// --- Shelf context menu ---
// The shelf's actions are app-owned: WebView2's native menu can only offer
// to share the page URL, and with nothing open it cannot share at all.
// Right-clicking anywhere on the shelf swallows the native menu; a book
// gets Open / Share PDF… for that book. The reader keeps the native menu
// (rewritten in Rust) for the open document.

function openShelfMenu(d, x, y) {
  shelfMenuDoc = d;
  const missing = d.exists === false;
  shelfMenuOpen.disabled = missing;
  shelfMenuShare.disabled = missing;
  shelfMenuHint.hidden = !missing;
  shelfMenu.hidden = false;
  // Measure after unhiding, then clamp the menu inside the viewport.
  const rect = shelfMenu.getBoundingClientRect();
  const left = Math.max(8, Math.min(x, window.innerWidth - rect.width - 8));
  const top = Math.max(8, Math.min(y, window.innerHeight - rect.height - 8));
  shelfMenu.style.left = `${left}px`;
  shelfMenu.style.top = `${top}px`;
  if (!missing) shelfMenuOpen.focus();
}

function closeShelfMenu() {
  if (shelfMenu.hidden) return;
  shelfMenuDoc = null;
  shelfMenu.hidden = true;
}

document.addEventListener('contextmenu', (e) => {
  if (shelf.hidden) return; // reader: WebView2's native menu, rewritten in Rust
  // Text fields (e.g. the password prompt over the shelf) keep the native
  // menu for cut/copy/paste.
  if (e.target instanceof Element && e.target.closest('input, textarea, [contenteditable="true"]')) {
    closeShelfMenu();
    return;
  }
  e.preventDefault();
  const book = e.target instanceof Element ? e.target.closest('.book') : null;
  const d = book ? shelfDocs.get(book) : null;
  if (!d) {
    closeShelfMenu();
    return;
  }
  let x = e.clientX;
  let y = e.clientY;
  if (!x && !y) {
    // The Menu key / Shift+F10 carry no pointer position.
    const rect = book.getBoundingClientRect();
    x = rect.left + rect.width / 2;
    y = rect.bottom;
  }
  openShelfMenu(d, x, y);
});

document.addEventListener('mousedown', (e) => {
  if (!shelfMenu.hidden && !shelfMenu.contains(e.target)) closeShelfMenu();
});
// Capture catches the shelf's own scrolling as well as any nested scroller.
document.addEventListener('scroll', closeShelfMenu, true);
window.addEventListener('blur', closeShelfMenu);

shelfMenuOpen.addEventListener('click', () => {
  const d = shelfMenuDoc;
  closeShelfMenu();
  if (d) openRecent(d);
});

shelfMenuShare.addEventListener('click', () => {
  const d = shelfMenuDoc;
  closeShelfMenu();
  if (d) shareRecent(d);
});

// --- Scene: rain (motion-aware) + lamp ---

for (let i = 0; i < 22; i++) {
  // mockup CSS targets bare spans inside .rain
  const drop = document.createElement('span');
  // deterministic pseudo-random layout so the scene is stable
  drop.style.left = `${(i * 47.3) % 100}%`;
  drop.style.animationDelay = `${(i * 137) % 900}ms`;
  drop.style.animationDuration = `${750 + ((i * 211) % 400)}ms`;
  rain.appendChild(drop);
}

function applyLamp(on) {
  lamp.classList.toggle('lampoff', !on);
  document.getElementById('scene').classList.toggle('lampoff', !on);
}

lamp.addEventListener('click', () => {
  const on = lamp.classList.contains('lampoff');
  applyLamp(on);
  invoke('set_setting', { key: 'lamp', value: on ? '1' : '0' }).catch(() => {});
});

sampleBookBtn.addEventListener('click', () => openSample());

// --- Settings modal ---

function refreshSettingsModal() {
  const theme = document.documentElement.dataset.theme;
  document.getElementById('set-theme-dark').classList.toggle('selected', theme === 'dark');
  document.getElementById('set-theme-light').classList.toggle('selected', theme === 'light');
  for (const m of ['full', 'reduced', 'off']) {
    document.getElementById(`set-motion-${m}`).classList.toggle('selected', m === motionMode);
  }
}

settingsBtn.addEventListener('click', () => {
  refreshSettingsModal();
  settingsModal.hidden = false;
});
settingsClose.addEventListener('click', () => {
  settingsModal.hidden = true;
});
settingsModal.addEventListener('mousedown', (e) => {
  if (e.target === settingsModal) settingsModal.hidden = true;
});

// Third-party notices: read the bundled resource once, then keep it in the
// DOM for the rest of the session. The backend falls back to the source-tree
// file for dev builds, so this also works under `tauri build --no-bundle`.
let noticesLoaded = false;

async function showNotices() {
  licensesModal.hidden = false;
  if (noticesLoaded) return;
  licensesText.textContent = 'Loading third-party licenses…';
  try {
    licensesText.textContent = await invoke('get_third_party_notices');
    noticesLoaded = true;
  } catch (error) {
    licensesText.textContent = `Could not load the third-party notices: ${String(error)}`;
  }
}

noticesLink.addEventListener('click', showNotices);
licensesClose.addEventListener('click', () => {
  licensesModal.hidden = true;
});
licensesModal.addEventListener('mousedown', (e) => {
  if (e.target === licensesModal) licensesModal.hidden = true;
});

// Every open entry point funnels through here: `opening` is the command
// promise and `retry` re-issues the same request — the same opaque document
// token or library id — after the user types a password. The webview never
// holds or resends a filesystem path.
async function openVia(opening, retry) {
  try {
    doc = await opening;
    pendingRetry = null;
    pwModal.hidden = true;
    applyDoc();
  } catch (err) {
    const msg = String(err);
    // Match loosely: the engine sends "password-required"/"password-wrong",
    // but any password-flavored error should open the prompt, not the status line.
    if (msg.toLowerCase().includes('password')) {
      pendingRetry = retry;
      pwSub.textContent = msg.includes('wrong')
        ? 'Wrong password — try again.'
        : 'Enter the password to open this PDF.';
      pwSub.classList.toggle('error', msg.includes('wrong'));
      pwInput.value = '';
      pwModal.hidden = false;
      pwInput.focus();
    } else {
      showToast(msg, { sticky: true });
    }
  }
}

// Rust minted this token when the user chose the file (picker, drop or
// command line); it is the only handle the webview gets, and the retry reuses
// it rather than naming a path.
function openToken(token, password = null) {
  return openVia(invoke('open_token', { token, password }), () => openToken(token, pwInput.value));
}

// Shelf click: the id names a row in the user's own library and Rust resolves
// the path from it. A locked book is retried by the same id.
function openRecent(entry, password = null) {
  return openVia(invoke('open_recent', { id: entry.id, password }), () => openRecent(entry, pwInput.value));
}

// The bundled sample book: the one document that needs no user choice.
function openSample() {
  return openVia(invoke('open_sample'), openSample);
}

pwOk.addEventListener('click', () => {
  if (pendingRetry) pendingRetry();
});
pwInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && pendingRetry) pendingRetry();
  if (e.key === 'Escape') pwModal.hidden = true;
  e.stopPropagation();
});
pwCancel.addEventListener('click', () => {
  pwModal.hidden = true;
  pendingRetry = null;
});

async function applyDoc() {
  showReader();
  docTitle.textContent = doc.fileName;
  const s = doc.state;
  zoomMode = s ? s.zoomMode : 'fitPage';
  zoomScale = s ? s.zoomScale : 1.0;
  scannedDismissed = await invoke('get_setting', { key: `scanned-dismissed:${doc.id}` })
    .then((v) => v === '1')
    .catch(() => false);
  notice.hidden = true;
  drawer.hidden = true;
  ribbon.hidden = true;
  bookmarks = new Map();
  highlights = [];
  refreshBookmarks().catch(() => {});
  invoke('list_highlights')
    .then((list) => {
      highlights = list;
      renderHighlights();
    })
    .catch(() => {});
  pageIndex = s ? s.lastPage : 0;
  mountCurrentView();
}

dismissNoticeBtn.addEventListener('click', () => {
  notice.hidden = true;
  scannedDismissed = true;
  if (doc) {
    invoke('set_setting', { key: `scanned-dismissed:${doc.id}`, value: '1' }).catch(() => {});
  }
});

openBtn.addEventListener('click', async () => {
  try {
    // The picker lives in Rust: it mints the opaque token before the webview
    // learns anything, then the normal token flow opens it.
    const chosen = await invoke('pick_document');
    if (chosen) openToken(chosen.token);
  } catch (err) {
    showToast(String(err), { sticky: true });
  }
});

listen('tauri://drag-enter', () => stage.classList.add('drag-over'));
listen('tauri://drag-leave', () => stage.classList.remove('drag-over'));
// OS drops are tokenized in Rust, which then announces the first PDF here.
// The raw `tauri://drag-drop` payload is deliberately ignored: the webview
// must never decide which paths the engine may open. A null payload means
// the drop held no PDF.
listen('open-requested', (e) => {
  stage.classList.remove('drag-over');
  if (e.payload) openToken(e.payload.token);
  else showToast("Drop a PDF file", { sticky: true });
});

// --- Sharing ---

// Both share entry points report the same text, so a dry run cannot silently
// swallow a share started from the context menu.
function shareStatus(info) {
  return info.dryRun
    ? `Would share ${info.fileName} (${info.itemCount} item${info.itemCount === 1 ? '' : 's'})`
    : `Share sheet opened for ${info.fileName}`;
}

// Thin wrapper: the backend decides whether a document is open, builds the
// Windows data package, and reports what it shared. Errors go to the toast.
async function shareDocument() {
  try {
    showToast(shareStatus(await invoke("share_document")), { sticky: true });
  } catch (err) {
    showToast(String(err), { sticky: true });
  }
}

// Shelf share: the backend resolves the book's path from the library by id,
// so this shares the right-clicked book without opening it and never trusts
// a path supplied by the page.
async function shareRecent(d) {
  try {
    showToast(shareStatus(await invoke("share_recent", { id: d.id })), { sticky: true });
  } catch (err) {
    showToast(String(err), { sticky: true });
  }
}

shareBtn.addEventListener('click', shareDocument);

// The WebView2 context-menu item shares on its own thread, so its outcome
// arrives as an event rather than an invoke rejection.
listen('share-dry-run', (event) => {
  showToast(shareStatus(event.payload), { sticky: true });
});

listen('share-error', (event) => {
  showToast(String(event.payload), { sticky: true });
});

// --- Navigation ---

prevBtn.addEventListener('click', () => navStep(-1));
nextBtn.addEventListener('click', () => navStep(1));

// Click the page indicator to type a page number directly (total stays).
pgIndicator.addEventListener('click', () => {
  if (!doc) return;
  pgIndicator.hidden = true;
  pgEdit.hidden = false;
  pgTotal.textContent = `/ ${doc.pageCount}`;
  pgInput.value = String(pageIndex + 1);
  pgInput.focus();
  pgInput.select();
});

function commitPageInput() {
  if (pgEdit.hidden) return; // Escape already cancelled
  const n = parseInt(pgInput.value, 10);
  pgEdit.hidden = true;
  pgIndicator.hidden = false;
  if (doc && Number.isFinite(n) && n >= 1 && n <= doc.pageCount) {
    if (viewMode === 'spread') gotoPageAnimated(n - 1);
    else showPage(n - 1);
  }
}

pgInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter') commitPageInput();
  if (e.key === 'Escape') {
    pgEdit.hidden = true;
    pgIndicator.hidden = false;
  }
  e.stopPropagation();
});
pgInput.addEventListener('blur', commitPageInput);

// Same for the zoom readout: click → type an exact percentage.
zoomPct.addEventListener('click', () => {
  if (!doc) return;
  zoomPct.hidden = true;
  zoomEdit.hidden = false;
  zoomInput.value = String(Math.round(cssScale() * 100));
  zoomInput.focus();
  zoomInput.select();
});

function commitZoomInput() {
  if (zoomEdit.hidden) return; // Escape already cancelled
  const n = parseFloat(zoomInput.value);
  zoomEdit.hidden = true;
  zoomPct.hidden = false;
  if (doc && Number.isFinite(n)) {
    zoomMode = 'custom';
    zoomScale = clampZoom(n / 100);
    renderCurrentPage();
  }
}

zoomInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter') commitZoomInput();
  if (e.key === 'Escape') {
    zoomEdit.hidden = true;
    zoomPct.hidden = false;
  }
  e.stopPropagation();
});
zoomInput.addEventListener('blur', commitZoomInput);

zoomOutBtn.addEventListener('click', () => zoomBy(1 / 1.25));
zoomInBtn.addEventListener('click', () => zoomBy(1.25));
fitWidthBtn.addEventListener('click', () => {
  zoomMode = 'fitWidth';
  renderCurrentPage();
});
fitPageBtn.addEventListener('click', () => {
  zoomMode = 'fitPage';
  renderCurrentPage();
});

function zoomBy(factor) {
  if (!doc) return;
  if (zoomMode !== 'custom') {
    zoomScale = cssScale(); // leave fit mode at the current effective scale
    zoomMode = 'custom';
  }
  zoomScale = clampZoom(zoomScale * factor);
  renderCurrentPage();
}

function updateChrome() {
  if (!doc) return;
  if (viewMode === 'spread') {
    pgIndicator.textContent = `PG ${pageIndex + 1}–${Math.min(pageIndex + 2, doc.pageCount)} / ${doc.pageCount}`;
    prevBtn.disabled = pageIndex <= 0;
    nextBtn.disabled = pageIndex + 2 > doc.pageCount - 1;
  } else {
    pgIndicator.textContent = `PG ${pageIndex + 1} / ${doc.pageCount}`;
    prevBtn.disabled = pageIndex === 0;
    nextBtn.disabled = pageIndex === doc.pageCount - 1;
  }
  zoomPct.textContent = `${Math.round(cssScale() * 100)}%`;
  viewToggle.textContent = viewMode === 'spread' ? '2PG' : '1PG';
}

// Write-through persistence: a 1-row UPDATE per turn is cheap (no debounce).
function persistState() {
  invoke('set_reading_state', { page: pageIndex, zoomMode, zoomScale }).catch(() => {});
}

// ============ BOOK VIEW (StPageFlip two-page spread, mockup port) ============

// longer turning time = floaty, light-page feel (user feedback: 700 ms
// snapped like a heavy page; partial drags scale proportionally)
const flipMs = () => (motionMode === 'full' ? 1100 : motionMode === 'reduced' ? 400 : 1);

function buildFlipbook(startIdx) {
  if (!doc || viewMode !== 'spread') return;
  // align to the left (even) page of the spread containing the target —
  // the engine's startPage does this internally, but our chrome state
  // (indicator, ribbon, bookmark toggle) needs to match the same spread
  startIdx -= startIdx % 2;
  pageIndex = startIdx;
  if (pageFlip) {
    try { pageFlip.destroy(); } catch (e) { /* destroy() throws on empty host */ }
    pageFlip = null;
    // destroy() removes the host element itself — put it back
    if (!document.contains(flipHost)) paperwrap.insertBefore(flipHost, flipRibbon);
  }
  flipHost.innerHTML = '';
  // the library leaves min-width/min-height on the host after destroy
  flipHost.style.minWidth = flipHost.style.minHeight = flipHost.style.maxWidth = '';
  const scale = cssScale();
  const pageW = Math.round(doc.pageWidth * scale);
  const pageH = Math.round(doc.pageHeight * scale);
  bookPageW = pageW;
  bookPageH = pageH;
  // host pinned to exactly 2 page widths — wider silently degrades to portrait
  flipHost.style.width = `${pageW * 2}px`;
  flipHost.style.height = `${pageH}px`;
  pageEls = [];
  for (let i = 0; i < doc.pageCount; i++) {
    const d = document.createElement('div');
    d.className = 'fpage';
    flipHost.appendChild(d);
    pageEls.push(d);
  }
  pageFlip = new St.PageFlip(flipHost, {
    width: pageW,
    height: pageH,
    size: 'fixed',
    usePortrait: false,
    singlePage: false,
    showCover: false,
    drawShadow: true,
    maxShadowOpacity: 0.35,
    flippingTime: flipMs(),
    swipeDistance: 20,
    showPageCorners: false,
    disableFlipByClick: false, // required — flipPrev() silently no-ops otherwise
    clickEventForward: true,
    useMouseEvents: true,
    mobileScrollSupport: false,
    autoSize: false,
    startPage: startIdx,
  });
  pageFlip.loadFromHTML(flipHost.querySelectorAll('.fpage'));
  pageFlip.on('flip', syncBookFromEngine);
  pageFlip.on('changeState', (s) => {
    fillAround(pageFlip.getCurrentPageIndex());
    if (s.data !== 'read') foldBookRibbon();
  });
  fillAround(startIdx);
  updateChrome();
  updateBookRibbon(false);
}

// Lazy render: each .fpage gets its blob-img only within ±3 of the current
// spread; farther pages are pruned so decoded blobs don't pile up.
async function renderBookPage(i) {
  if (!doc || i < 0 || i >= doc.pageCount) return;
  const el = pageEls[i];
  if (!el || el.dataset.filled) return;
  el.dataset.filled = '1';
  const css = cssScale();
  const scale = css * (window.devicePixelRatio || 1);
  try {
    const bytes = await invoke('render_page', { index: i, scale });
    // host rebuilt or page pruned while the render was in flight
    if (!pageFlip || !el.dataset.filled || el.dataset.pruned) return;
    const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: 'image/png' }));
    const img = document.createElement('img');
    img.className = 'fpage-img';
    img.alt = `Page ${i + 1}`;
    img.dataset.url = url;
    // The flip engine sizes every leaf to the book's reference page, so a
    // page with a different size/orientation is laid out at its own point
    // size × zoom, centred and downscaled only if it would overflow the
    // slot — never stretched to the slot's aspect. Reference-sized pages
    // keep filling the slot exactly as before.
    const [pw, ph] = pageSize(i);
    const reference =
      Math.abs(pw - doc.pageWidth) < 0.01 && Math.abs(ph - doc.pageHeight) < 0.01;
    if (!reference) {
      const dispW = pw * css;
      const dispH = ph * css;
      const fit = Math.min(1, bookPageW / dispW, bookPageH / dispH);
      img.style.position = 'absolute';
      img.style.left = `${(bookPageW - dispW * fit) / 2}px`;
      img.style.top = `${(bookPageH - dispH * fit) / 2}px`;
      img.style.width = `${dispW * fit}px`;
      img.style.height = `${dispH * fit}px`;
    }
    img.src = url;
    el.replaceChildren(img);
  } catch (err) {
    showToast(String(err), { sticky: true });
  }
}

function fillAround(center) {
  for (let i = center - 3; i <= center + 3; i++) renderBookPage(i);
  pruneAround(center);
}

function pruneAround(center) {
  pageEls.forEach((el, i) => {
    if (Math.abs(i - center) > 3 && el.dataset.filled) {
      const img = el.querySelector('img');
      if (img?.dataset.url) URL.revokeObjectURL(img.dataset.url);
      delete el.dataset.filled;
      el.dataset.pruned = '1';
      el.replaceChildren();
    } else if (el.dataset.pruned) {
      delete el.dataset.pruned;
    }
  });
}

function syncBookFromEngine() {
  if (!pageFlip) return;
  pageIndex = pageFlip.getCurrentPageIndex();
  persistState();
  fillAround(pageIndex);
  updateChrome();
  updateBookRibbon(false);
}

// Ribbon in spread mode: sits on whichever visible page is bookmarked —
// right page by default, left page offset by half the host width.
function updateBookRibbon(animate) {
  const bmPage = [pageIndex, pageIndex + 1].find((p) => bookmarks.has(p));
  const bm = bmPage != null ? bookmarks.get(bmPage) : null;
  const wasVisible = !flipRibbon.hidden;
  if (bm) {
    flipRibbon.dataset.color = bm.color;
    const off = Math.round(24 * cssScale());
    flipRibbon.style.right = bmPage === pageIndex ? `calc(50% + ${off}px)` : `${off}px`;
    flipRibbon.hidden = false;
    if (animate && !wasVisible) {
      flipRibbon.classList.remove('place');
      void flipRibbon.offsetWidth; // restart animation
      flipRibbon.classList.add('place');
    }
  } else if (wasVisible) {
    flipRibbon.hidden = true;
  }
  bmToggle.classList.toggle('bookmarked', Boolean(bm));
}

// fold the ribbon away while pages are turning; syncBookFromEngine restores
function foldBookRibbon() {
  flipRibbon.hidden = true;
}

function refreshRibbon(animate) {
  if (viewMode === 'spread') updateBookRibbon(animate);
  else updateRibbon(animate);
}

// --- View switching (one-page slide ↔ two-page spread) ---

function setViewMode(mode) {
  if (!doc || mode === viewMode) return;
  viewMode = mode;
  invoke('set_setting', { key: 'viewMode', value: mode }).catch(() => {});
  if (mode === 'spread') {
    pageWrap.hidden = true;
    notice.hidden = true; // scanned notice is a one-page-mode concern
    ribbon.hidden = true;
    paperwrap.hidden = false;
    buildFlipbook(pageIndex);
  } else {
    paperwrap.hidden = true;
    showPage(pageIndex);
  }
  updateChrome();
}

viewToggle.addEventListener('click', () => {
  setViewMode(viewMode === 'spread' ? 'single' : 'spread');
});

// Mount whichever view is active for the current document position.
function mountCurrentView() {
  if (viewMode === 'spread') {
    pageWrap.hidden = true;
    paperwrap.hidden = false;
    buildFlipbook(pageIndex);
  } else {
    paperwrap.hidden = true;
    showPage(pageIndex);
  }
}

// Re-render/redisplay the current position (zoom, fit, resize changes).
function renderCurrentPage() {
  if (!doc) return;
  // A zoom or fit change invalidates the pixels and travel a slide measured;
  // settle it first for every entry point (buttons, keys, wheel, resize).
  settleSlide();
  if (viewMode === 'spread') buildFlipbook(pageIndex);
  else showPage(pageIndex);
}

// --- Shared navigation ---

function navStep(dir) {
  if (!doc) return;
  if (viewMode === 'spread') {
    if (!pageFlip) return;
    dir > 0 ? pageFlip.flipNext() : pageFlip.flipPrev();
  } else {
    doSlide(dir, pageIndex + dir);
  }
}

function navHome() {
  if (!doc) return;
  if (viewMode === 'spread') {
    if (!pageFlip) return;
    pageFlip.turnToPage(0);
    syncBookFromEngine();
  } else {
    doSlide(-1, 0);
  }
}

function navEnd() {
  if (!doc) return;
  const last = doc.pageCount - 1;
  if (viewMode === 'spread') {
    if (!pageFlip) return;
    pageFlip.turnToPage(last - (last % 2));
    syncBookFromEngine();
  } else {
    doSlide(1, last);
  }
}

// Bookmark/drawer/page-input jumps: riffle in spread (fast, adaptive speed),
// quick slide in one-page mode (mockup gotoPageAnimated port).
function gotoPageAnimated(targetIdx) {
  if (!doc) return;
  targetIdx = Math.max(0, Math.min(doc.pageCount - 1, targetIdx));
  if (viewMode === 'spread') {
    if (!pageFlip) return;
    const cur = pageFlip.getCurrentPageIndex();
    if (targetIdx === cur) { syncBookFromEngine(); return; }
    if (motionMode === 'off') { pageFlip.turnToPage(targetIdx); syncBookFromEngine(); return; }
    const sheets = Math.max(1, Math.ceil(Math.abs(targetIdx - cur) / 2));
    const per = Math.max(70, Math.min(180, Math.round(900 / sheets)));
    const st = pageFlip.getSettings();
    const orig = st.flippingTime;
    st.flippingTime = per;
    let restored = false;
    const restore = (s) => {
      if (s.data === 'read' && !restored) { restored = true; st.flippingTime = orig; }
    };
    pageFlip.on('changeState', restore);
    pageFlip.flip(targetIdx, 'top');
  } else {
    doSlide(targetIdx > pageIndex ? 1 : -1, targetIdx);
  }
}

// --- One-page drag-follow slide (mockup port) ---

function spInit() {
  sp = { cur: spA, nxt: spB, anim: false, gen: 0, off: 0, curOff: 0 };
}

async function spRender(el, index) {
  const img = el.querySelector('img');
  const scale = cssScale(index) * (window.devicePixelRatio || 1);
  try {
    const bytes = await invoke('render_page', { index, scale });
    const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: 'image/png' }));
    if (img.dataset.url) URL.revokeObjectURL(img.dataset.url);
    img.dataset.url = url;
    img.onload = () => { img.style.visibility = ''; };
    img.src = url;
    el.dataset.page = String(index); // marks this slot's content for reuse
  } catch (err) {
    showToast(String(err), { sticky: true });
    img.style.visibility = '';
  }
}

// Size a slide slot to the page it carries and place it at the centre of
// the clip. Explicit left/top instead of auto margins: an absolutely
// positioned slot wider than its container gets margin-left 0 (negative
// auto margins resolve asymmetrically), which left the incoming landscape
// page flush against one edge and jumped when the wrap was re-sized.
function sizeSlideSlot(el, target) {
  const [w, h] = pageSize(target);
  const scale = cssScale(target);
  const wrapW = pageWrap.offsetWidth;
  const wrapH = pageWrap.offsetHeight;
  const slotW = Math.round(w * scale);
  const slotH = Math.round(h * scale);
  el.style.width = `${slotW}px`;
  el.style.height = `${slotH}px`;
  el.style.left = `${(wrapW - slotW) / 2}px`;
  el.style.top = `${(wrapH - slotH) / 2}px`;
  // inset:0 in CSS also sets right/bottom; drop them so they cannot
  // over-constrain (or stretch) the explicitly positioned box.
  el.style.right = 'auto';
  el.style.bottom = 'auto';
}

// Translation currently painted on a slot. A slot can still be mid-bounce
// from an aborted turn when the next one starts, and getBoundingClientRect
// includes that transform.
function currentTranslateX(el) {
  const transform = getComputedStyle(el).transform;
  if (!transform || transform === 'none') return 0;
  return new DOMMatrixReadOnly(transform).m41;
}

// Travel that moves a slot wholly outside the clip on its `dir` side,
// measured from the laid-out box rather than assumed equal to the clip: a
// mixed-size document's incoming page can be wider or narrower than the
// page on screen, and both need their own distance to start and end hidden.
// Subtract any in-flight translation, or an abort's bounce would shorten
// the measured travel and leave the outgoing page partly visible.
function offscreenOffset(el, dir) {
  const clip = el.parentElement.getBoundingClientRect();
  const r = el.getBoundingClientRect();
  const dx = currentTranslateX(el);
  const gap = dir > 0 ? clip.right - (r.left - dx) : clip.left - (r.right - dx);
  // 1 px of guard so subpixel layout cannot leave a sliver at rest.
  return dir > 0 ? Math.ceil(gap) + 1 : Math.floor(gap) - 1;
}

function spPrepare(dir, target) {
  sp.nxt.hidden = false;
  sp.nxt.style.transition = 'none';
  sp.nxt.style.transform = 'none'; // measure the box without a stale slide offset
  sizeSlideSlot(sp.nxt, target);
  sp.off = offscreenOffset(sp.nxt, dir);
  sp.curOff = offscreenOffset(sp.cur, -dir);
  sp.nxt.style.transform = `translateX(${sp.off}px)`;
  sp.nxt.getBoundingClientRect(); // force reflow so the transition runs
  // prefetched slot already holds the target — slide with real content
  if (sp.nxt.dataset.page === String(target)) return null;
  // otherwise blank paper until the render lands — no stale-image flicker
  sp.nxt.querySelector('img').style.visibility = 'hidden';
  return spRender(sp.nxt, target);
}

// Keep the next page pre-rendered in the hidden slide slot so forward turns
// always carry content from the first frame (kills the blank→content pop).
function spPrefetch() {
  if (!doc || viewMode !== 'single' || !sp) return;
  const next = pageIndex + 1;
  if (next > doc.pageCount - 1) return;
  if (spB.dataset.page === String(next)) return; // already holding it
  spRender(spB, next);
}

function spFinalize() {
  // canonical roles restored: spA (holding #page-img) is always the current
  sp.cur = spA;
  sp.nxt = spB;
  spB.hidden = true;
  spA.style.transition = 'none';
  spA.style.transform = 'translateX(0)';
  textHost.hidden = hlHost.hidden = false;
  sp.anim = false;
}

// A zoom, fit or viewport change invalidates the size and travel an active
// slide measured. Stop it where it is and show the page that is current at
// this instant at the new layout; stale completions are ignored via sp.gen.
function settleSlide() {
  if (!sp) return;
  if (!spGrab && !sp.anim && !spSettleTimer) return; // nothing in flight
  if (spSettleTimer) {
    clearTimeout(spSettleTimer);
    spSettleTimer = null;
  }
  spGrab = null; // the drag's geometry no longer applies
  sp.gen += 1;
  spFinalize();
  updateRibbon(false);
}

// Complete a committed slide after its animation runs. `gen` makes this a
// no-op if a layout change settled the slide first (possibly after the
// target render had already started).
function scheduleSlideFinish(target, dur) {
  const gen = ++sp.gen;
  const timer = setTimeout(async () => {
    if (spSettleTimer === timer) spSettleTimer = null;
    if (sp.gen !== gen) return;
    await showPage(target);
    if (sp.gen === gen) spFinalize();
  }, dur);
  spSettleTimer = timer;
}

// slide turns get the same floaty, light-page feel as the flip (user
// feedback: 260/120 ms read as an instant flick, not a page turning)
const SLIDE_EASE = 'cubic-bezier(0.22, 0.61, 0.36, 1)';
const slideMs = () => (motionMode === 'full' ? 420 : motionMode === 'reduced' ? 220 : 0);

function doSlide(dir, target) {
  if (!doc || viewMode !== 'single' || !sp || sp.anim) return;
  target = Math.max(0, Math.min(doc.pageCount - 1, target));
  if (target === pageIndex) return;
  const dur = slideMs();
  if (dur === 0) { showPage(target); return; }
  sp.anim = true;
  ribbon.hidden = true; // ribbon re-appears on the target page via showPage
  textHost.hidden = hlHost.hidden = true;
  // start moving immediately — no dead pause on the old page; the incoming
  // page hides until its render lands and content pops in mid-slide
  spPrepare(dir, target);
  sp.cur.style.transition = sp.nxt.style.transition = `transform ${dur}ms ${SLIDE_EASE}`;
  sp.cur.style.transform = `translateX(${sp.curOff}px)`;
  sp.nxt.style.transform = 'translateX(0)';
  // real pipeline on arrival: layers, ribbon, chrome, persist
  scheduleSlideFinish(target, dur);
}

pageWrap.addEventListener('pointerdown', (e) => {
  if (!doc || viewMode !== 'single' || !sp || sp.anim) return;
  const overflowing =
    stage.scrollHeight > stage.clientHeight + 1 || stage.scrollWidth > stage.clientWidth + 1;
  if (overflowing) return; // in-page scroll wins when zoomed past fit
  const r = pageWrap.getBoundingClientRect();
  const x = e.clientX - r.left;
  let dir = 0;
  if (x > r.width * 0.72) dir = 1;
  else if (x < r.width * 0.28) dir = -1;
  else return;
  if (dir > 0 && pageIndex >= doc.pageCount - 1) return;
  if (dir < 0 && pageIndex <= 0) return;
  // A previous abort may still be bouncing back with a restore timeout
  // pending; settle it (and invalidate its token) before this gesture hides
  // the layers, or the old timeout would hide the incoming slot and unhide
  // the text layer/ribbon mid-drag.
  settleSlide();
  spGrab = { dir, x0: e.clientX, w: r.width, started: false, dx: 0 };
  e.preventDefault();
});

document.addEventListener('pointermove', (e) => {
  if (!spGrab || !sp) return;
  let dx = e.clientX - spGrab.x0;
  dx = spGrab.dir > 0 ? Math.min(0, dx) : Math.max(0, dx);
  if (!spGrab.started) {
    if (Math.abs(dx) <= 8) return;
    spGrab.started = true;
    ribbon.hidden = true;
    textHost.hidden = hlHost.hidden = true;
    hideSelPopup();
    hideHlPopup();
    spPrepare(spGrab.dir, pageIndex + spGrab.dir);
  }
  spGrab.dx = dx;
  e.preventDefault();
  // sp.off is set by spPrepare from the actual slot width (mixed sizes).
  sp.cur.style.transform = `translateX(${dx}px)`;
  sp.nxt.style.transform = `translateX(${sp.off + dx}px)`;
});

document.addEventListener('pointerup', () => {
  if (!spGrab || !sp) return;
  const g = spGrab;
  spGrab = null;
  if (!g.started) return;
  const dur = motionMode === 'full' ? 300 : motionMode === 'reduced' ? 160 : 0;
  const commit = Math.abs(g.dx) > g.w * 0.25;
  sp.cur.style.transition = sp.nxt.style.transition = dur ? `transform ${dur}ms ${SLIDE_EASE}` : 'none';
  if (commit) {
    sp.anim = true;
    sp.cur.style.transform = `translateX(${sp.curOff}px)`;
    sp.nxt.style.transform = 'translateX(0)';
    scheduleSlideFinish(pageIndex + g.dir, dur);
  } else {
    // abort: slide both back, restore layers
    sp.cur.style.transform = 'translateX(0)';
    sp.nxt.style.transform = `translateX(${sp.off}px)`;
    const gen = ++sp.gen;
    const timer = setTimeout(() => {
      if (spSettleTimer === timer) spSettleTimer = null;
      if (sp.gen !== gen) return; // settled by a layout change meanwhile
      sp.nxt.hidden = true;
      sp.cur.style.transition = 'none';
      textHost.hidden = hlHost.hidden = false;
      updateRibbon(false);
    }, dur);
    spSettleTimer = timer;
  }
});

window.addEventListener('keydown', (e) => {
  // F11 toggles fullscreen everywhere (shelf included).
  if (e.key === 'F11') {
    e.preventDefault();
    const w = window.__TAURI__.window.getCurrentWindow();
    w.isFullscreen().then((f) => w.setFullscreen(!f)).catch(() => {});
    return;
  }
  // The shelf menu works with no document open, so it closes before the
  // reader-only shortcuts below.
  if (e.key === 'Escape' && !shelfMenu.hidden) {
    closeShelfMenu();
    return;
  }
  if (!doc || !pwModal.hidden) return;
  if (e.target instanceof HTMLInputElement) return; // typing in an input
  // Ctrl+Shift+S shares the open PDF; plain Ctrl+S is left alone (WebView2
  // may use it for "save page", and we have nothing to save).
  if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 's') {
    e.preventDefault();
    shareDocument();
    return;
  }
  switch (e.key) {
    case 'ArrowLeft':
    case 'PageUp':
      navStep(-1);
      break;
    case 'ArrowRight':
    case 'PageDown':
    case ' ':
      e.preventDefault();
      navStep(1);
      break;
    case 'Home':
      navHome();
      break;
    case 'End':
      navEnd();
      break;
    case '+':
    case '=':
      if (e.ctrlKey) {
        e.preventDefault();
        zoomBy(1.25);
      }
      break;
    case '-':
      if (e.ctrlKey) {
        e.preventDefault();
        zoomBy(1 / 1.25);
      }
      break;
    case 'Escape':
      if (!drawer.hidden) drawer.hidden = true;
      else if (!licensesModal.hidden) licensesModal.hidden = true;
      else if (!settingsModal.hidden) settingsModal.hidden = true;
      break;
  }
});

// Scroll wheel pages when the page fits the viewport; when zoomed in, the
// wheel scrolls natively within the page. Ctrl+wheel zooms. Accumulated +
// locked out so trackpads don't skip multiple pages per flick.
let wheelAcc = 0;
let wheelLockUntil = 0;
stage.addEventListener(
  'wheel',
  (e) => {
    if (!doc) return;
    if (e.ctrlKey) {
      e.preventDefault();
      zoomBy(e.deltaY < 0 ? 1.1 : 1 / 1.1);
      return;
    }
    const overflowing =
      stage.scrollHeight > stage.clientHeight + 1 ||
      stage.scrollWidth > stage.clientWidth + 1;
    if (overflowing) return; // let the stage scroll natively
    e.preventDefault();
    const now = performance.now();
    if (now < wheelLockUntil) return;
    wheelAcc += e.deltaY;
    if (Math.abs(wheelAcc) >= 60) {
      navStep(wheelAcc > 0 ? 1 : -1);
      wheelAcc = 0;
      wheelLockUntil = now + 250;
    }
  },
  { passive: false },
);

// Fit modes follow the window size; custom zoom is window-independent.
let resizeTimer = null;
window.addEventListener('resize', () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => {
    if (!doc) return;
    // The slide's clip geometry came from the old viewport, in every zoom
    // mode — even custom (no re-render) must not leave it mid-flight.
    settleSlide();
    if (zoomMode === 'custom') updateChrome();
    else renderCurrentPage();
  }, 150);
});

// --- Titlebar settings ---

function applyTheme(theme) {
  document.documentElement.dataset.theme = theme;
  invoke('set_setting', { key: 'theme', value: theme }).catch(() => {});
}

themeToggle.addEventListener('click', () => {
  applyTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark');
});
document.getElementById('set-theme-dark').addEventListener('click', () => applyTheme('dark'));
document.getElementById('set-theme-light').addEventListener('click', () => applyTheme('light'));

const MOTION_MODES = ['full', 'reduced', 'off'];
const MOTION_LABELS = { full: 'FULL', reduced: 'RED', off: 'OFF' };

function applyMotion(mode) {
  motionMode = mode;
  document.documentElement.dataset.motion = mode;
  motionToggle.textContent = MOTION_LABELS[mode];
  invoke('set_setting', { key: 'motion', value: mode }).catch(() => {});
}

motionToggle.addEventListener('click', () => {
  applyMotion(MOTION_MODES[(MOTION_MODES.indexOf(motionMode) + 1) % MOTION_MODES.length]);
});
for (const m of MOTION_MODES) {
  document.getElementById(`set-motion-${m}`).addEventListener('click', () => applyMotion(m));
}

// Real moon phase for the shelf window, quantized to the 8 classic
// sectors (0=new, 2=first quarter, 4=full, 6=last quarter). Reference
// new moon: 2000-01-06 18:14 UTC; synodic period 29.530588861 days.
const MOON_PHASES = [
  'new moon', 'waxing crescent', 'first quarter', 'waxing gibbous',
  'full moon', 'waning gibbous', 'last quarter', 'waning crescent',
];

function moonPhaseIndex(date = new Date()) {
  const SYNODIC = 29.530588861;
  const KNOWN_NEW = Date.UTC(2000, 0, 6, 18, 14);
  const days = (date.getTime() - KNOWN_NEW) / 86400000;
  const frac = (((days % SYNODIC) + SYNODIC) % SYNODIC) / SYNODIC;
  return Math.round(frac * 8) % 8;
}

// Toast for small notices (window-count warning) and results/errors.
// Result toasts are STICKY (stay until the × is clicked — they used to
// persist on the old status line); info toasts auto-fade. Re-showing resets
// both the hide and fade timers so a back-to-back message can't be eaten
// by the previous one's fade-out.
let toastHideTimer = null;
let toastFadeTimer = null;
function showToast(text, { ms = 4000, sticky = false, action = null } = {}) {
  const el = document.getElementById('toast');
  undoBatch = [];
  el.replaceChildren();
  const span = document.createElement('span');
  span.className = 'toast-text';
  span.textContent = text;
  el.appendChild(span);
  if (action) {
    const btn = document.createElement('button');
    btn.className = 'toast-action';
    btn.textContent = action.label;
    btn.addEventListener('click', () => {
      hideToast();
      action.fn();
    });
    el.appendChild(btn);
  }
  if (sticky) {
    const close = document.createElement('button');
    close.className = 'toast-close';
    close.textContent = '×';
    close.title = 'Dismiss';
    close.addEventListener('click', hideToast);
    el.appendChild(close);
  }
  el.hidden = false;
  el.classList.remove('fading');
  clearTimeout(toastHideTimer);
  clearTimeout(toastFadeTimer);
  if (!sticky) {
    toastHideTimer = setTimeout(() => {
      el.classList.add('fading');
      toastFadeTimer = setTimeout(() => { el.hidden = true; }, motionMode === 'off' ? 0 : 220);
    }, ms);
  }
}

function hideToast() {
  const el = document.getElementById('toast');
  undoBatch = [];
  clearTimeout(toastHideTimer);
  clearTimeout(toastFadeTimer);
  el.hidden = true;
}

// Window identity: this process claimed a numbered slot by holding
// <data dir>/slots/slot-N.lock at startup. Show the chip + OS title. There
// is no hard cap (user decision): past WARN_THRESHOLD windows we show a
// "may affect performance" toast but keep running; a claim that failed for
// an I/O reason (or the pathological scan bound) runs normally, unnumbered.
// `data-window-slot` is the boot marker for the e2e harness.
async function initWindowSlot() {
  const claim = await invoke('window_slot').catch((error) => ({
    slot: null,
    full: false,
    error: String(error),
  }));
  if (claim?.slot == null) {
    document.documentElement.dataset.windowSlot = 'unavailable';
    console.warn('window slot unavailable:', claim?.full ? 'scan bound reached' : (claim?.error ?? 'unknown error'));
    return true;
  }
  document.documentElement.dataset.windowSlot = 'slot';
  const chip = document.getElementById('win-chip');
  chip.hidden = false;
  chip.dataset.slot = ((claim.slot - 1) % 5) + 1; // colors cycle the palette
  chip.textContent = claim.slot;
  window.__TAURI__.window.getCurrentWindow().setTitle(`Hearthside Reader #${claim.slot}`);
  if (claim.slot > 5) {
    showToast("More than 5 reading windows may affect your PC performance.", { ms: 6000 });
  }
  return true;
}

async function boot() {
  if (!(await initWindowSlot())) return;
  // Read the version from the bundle so the settings modal can never drift
  // from tauri.conf.json/Cargo.toml again.
  const app = window.__TAURI__.app;
  if (app) {
    app
      .getVersion()
      .then((version) => {
        document.getElementById('app-version').textContent = `v${version}`;
      })
      .catch(() => {});
  }
  const moon = document.querySelector('.moon');
  const phase = moonPhaseIndex();
  moon.dataset.phase = phase;
  moon.title = `Moon: ${MOON_PHASES[phase]}`;
  viewMode = (await invoke('get_setting', { key: 'viewMode' }).catch(() => null)) || 'single';
  spInit();
  const theme = await invoke('get_setting', { key: 'theme' }).catch(() => null);
  if (theme) document.documentElement.dataset.theme = theme;
  const motion = await invoke('get_setting', { key: 'motion' }).catch(() => null);
  applyMotion(
    motion ||
      (window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'reduced' : 'full'),
  );
  const lampOn = await invoke('get_setting', { key: 'lamp' }).catch(() => null);
  applyLamp(lampOn !== '0'); // lamp defaults to on (mockup parity)
  // One line about data an older build left behind (migration fallback).
  const migrationNotice = await invoke('migration_notice').catch(() => null);
  if (migrationNotice) {
    const el = document.getElementById('migration-notice');
    el.textContent = migrationNotice;
    el.hidden = false;
  }
  showShelf();
  // A document named on the command line / "Open with…" was tokenized at
  // startup; take it once. After a reload the shelf is the landing page.
  const startup = await invoke('take_startup_document').catch(() => null);
  if (startup) openToken(startup.token);
}

boot();
