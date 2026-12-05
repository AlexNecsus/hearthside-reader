const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const dialog = window.__TAURI__.dialog;

const stage = document.getElementById('stage');
const pageWrap = document.getElementById('page-wrap');
const img = document.getElementById('page-img');
const textHost = document.getElementById('text-layer-host');
const hlHost = document.getElementById('hl-layer-host');
const ribbon = document.getElementById('ribbon');
const statusEl = document.getElementById('status');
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
const logo = document.getElementById('logo');
const sampleBookBtn = document.getElementById('sample-book');
const toolbar = document.getElementById('toolbar');
const settingsBtn = document.getElementById('settings-btn');
const settingsModal = document.getElementById('settings-modal');
const settingsClose = document.getElementById('settings-close');
const lamp = document.getElementById('lamp');
const rain = document.getElementById('rain');

// --- Reader state (mirrors what gets persisted per document) ---
let doc = null; // DocInfo from the backend
let pageIndex = 0;
let zoomMode = 'fitPage'; // 'fitPage' | 'fitWidth' | 'custom'
let zoomScale = 1.0; // custom-mode CSS scale
let objectUrl = null;
let requestId = 0; // stale-response guard: latest request wins
let textRequestId = 0;
let currentTextPage = null; // TextPageInfo for the displayed page
let scannedDismissed = false; // per current document
let pendingPath = null; // file waiting on the password modal
let bookmarks = new Map(); // page -> { color, label, caption }
let highlights = []; // [{ id, page, color, quads, text }]
let pendingHighlightId = null; // highlight awaiting remove confirmation
let motionMode = 'full'; // 'full' | 'reduced' | 'off'

const ZOOM_MIN = 0.25;
const ZOOM_MAX = 4.0;
const clampZoom = (s) => Math.min(Math.max(s, ZOOM_MIN), ZOOM_MAX);
const BM_COLORS = ['lavender', 'teal', 'sage', 'rose'];

function cssScale() {
  if (zoomMode === 'custom') return clampZoom(zoomScale);
  const pad = 48;
  const rect = stage.getBoundingClientRect();
  const availW = Math.max(rect.width - pad * 2, 50);
  const availH = Math.max(rect.height - pad * 2, 50);
  const fitW = availW / doc.pageWidth;
  const fitH = availH / doc.pageHeight;
  return zoomMode === 'fitWidth' ? fitW : Math.min(fitW, fitH);
}

async function showPage(index) {
  if (!doc) return;
  pageIndex = Math.max(0, Math.min(index, doc.pageCount - 1));
  const my = ++requestId;
  statusEl.textContent = 'Rendering…';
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
    img.style.width = `${Math.round(doc.pageWidth * css)}px`;
    img.style.height = `${Math.round(doc.pageHeight * css)}px`;
    pageWrap.hidden = false;
    statusEl.textContent = '';
    updateChrome();
    updateRibbon(false);
    persistState();
    hideSelPopup();
    hideHlPopup();
    loadTextLayer(pageIndex);
  } catch (err) {
    if (my === requestId) statusEl.textContent = String(err);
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
      statusEl.textContent = String(err);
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
    statusEl.textContent = String(err);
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
    updateRibbon(true);
    renderDrawer();
  } catch (err) {
    statusEl.textContent = String(err);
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
      updateRibbon(false);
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
      updateRibbon(false);
      renderDrawer();
    });

    entry.addEventListener('click', () => showPage(bm.page));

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

async function renderShelf() {
  shelfGrid.innerHTML = '';
  let recents = [];
  try {
    recents = await invoke('list_recent_documents');
  } catch (err) {
    statusEl.textContent = String(err);
  }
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
    book.title = d.exists ? d.path : `${d.path} (file not found — moved or deleted)`;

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
    book.addEventListener('click', () => openPath(d.path));
    shelfGrid.appendChild(book);
  }
  // Mockup's "+" tile — the shelf's own open affordance.
  const add = document.createElement('button');
  add.className = 'addbook';
  add.textContent = '+';
  add.title = 'Open PDF…';
  add.addEventListener('click', () => openBtn.click());
  shelfGrid.appendChild(add);
}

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

sampleBookBtn.addEventListener('click', () => openPath(null));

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

async function openPath(path, password = null) {
  statusEl.textContent = 'Opening…';
  try {
    doc = await invoke('open_document', { path, password });
    pwModal.hidden = true;
    applyDoc();
  } catch (err) {
    const msg = String(err);
    // Match loosely: the engine sends "password-required"/"password-wrong",
    // but any password-flavored error should open the prompt, not the status line.
    if (msg.toLowerCase().includes('password')) {
      pendingPath = path;
      pwSub.textContent = msg.includes('wrong')
        ? 'Wrong password — try again.'
        : 'Enter the password to open this PDF.';
      pwSub.classList.toggle('error', msg.includes('wrong'));
      pwInput.value = '';
      pwModal.hidden = false;
      pwInput.focus();
      statusEl.textContent = '';
    } else {
      statusEl.textContent = msg;
    }
  }
}

pwOk.addEventListener('click', () => {
  if (pendingPath) openPath(pendingPath, pwInput.value);
});
pwInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && pendingPath) openPath(pendingPath, pwInput.value);
  if (e.key === 'Escape') pwModal.hidden = true;
  e.stopPropagation();
});
pwCancel.addEventListener('click', () => {
  pwModal.hidden = true;
  pendingPath = null;
  statusEl.textContent = 'Open cancelled.';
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
  showPage(s ? s.lastPage : 0);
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
    const path = await dialog.open({
      multiple: false,
      filters: [{ name: 'PDF', extensions: ['pdf'] }],
    });
    if (path) openPath(path);
  } catch (err) {
    statusEl.textContent = String(err);
  }
});

listen('tauri://drag-enter', () => stage.classList.add('drag-over'));
listen('tauri://drag-leave', () => stage.classList.remove('drag-over'));
listen('tauri://drag-drop', (e) => {
  stage.classList.remove('drag-over');
  const path = (e.payload.paths || []).find((p) => p.toLowerCase().endsWith('.pdf'));
  if (path) openPath(path);
  else statusEl.textContent = 'Drop a PDF file';
});

// --- Navigation ---

prevBtn.addEventListener('click', () => showPage(pageIndex - 1));
nextBtn.addEventListener('click', () => showPage(pageIndex + 1));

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
    showPage(n - 1);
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
    showPage(pageIndex);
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
  showPage(pageIndex);
});
fitPageBtn.addEventListener('click', () => {
  zoomMode = 'fitPage';
  showPage(pageIndex);
});

function zoomBy(factor) {
  if (!doc) return;
  if (zoomMode !== 'custom') {
    zoomScale = cssScale(); // leave fit mode at the current effective scale
    zoomMode = 'custom';
  }
  zoomScale = clampZoom(zoomScale * factor);
  showPage(pageIndex);
}

function updateChrome() {
  pgIndicator.textContent = `PG ${pageIndex + 1} / ${doc.pageCount}`;
  prevBtn.disabled = pageIndex === 0;
  nextBtn.disabled = pageIndex === doc.pageCount - 1;
  zoomPct.textContent = `${Math.round(cssScale() * 100)}%`;
}

// Write-through persistence: a 1-row UPDATE per turn is cheap (no debounce).
function persistState() {
  invoke('set_reading_state', { page: pageIndex, zoomMode, zoomScale }).catch(() => {});
}

window.addEventListener('keydown', (e) => {
  if (!doc || !pwModal.hidden) return;
  if (e.target instanceof HTMLInputElement) return; // typing in an input
  switch (e.key) {
    case 'ArrowLeft':
    case 'PageUp':
      showPage(pageIndex - 1);
      break;
    case 'ArrowRight':
    case 'PageDown':
    case ' ':
      e.preventDefault();
      showPage(pageIndex + 1);
      break;
    case 'Home':
      showPage(0);
      break;
    case 'End':
      showPage(doc.pageCount - 1);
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
      showPage(pageIndex + (wheelAcc > 0 ? 1 : -1));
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
    if (zoomMode === 'custom') updateChrome();
    else showPage(pageIndex);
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

// Window identity: this process claimed a numbered slot (1..=5) via a
// named mutex at startup. Show the chip + OS title; when the cap is hit
// (no slot), show the notice and close this window shortly after.
async function initWindowSlot() {
  const slot = await invoke('window_slot').catch(() => null);
  if (!slot) {
    document.getElementById('cap-notice').hidden = false;
    setTimeout(() => window.__TAURI__.window.getCurrentWindow().close(), 3500);
    return false;
  }
  const chip = document.getElementById('win-chip');
  chip.hidden = false;
  chip.dataset.slot = slot;
  chip.textContent = slot;
  window.__TAURI__.window.getCurrentWindow().setTitle(`Hearthside Reader #${slot}`);
  return true;
}

async function boot() {
  if (!(await initWindowSlot())) return;
  const moon = document.querySelector('.moon');
  const phase = moonPhaseIndex();
  moon.dataset.phase = phase;
  moon.title = `Moon: ${MOON_PHASES[phase]}`;
  const theme = await invoke('get_setting', { key: 'theme' }).catch(() => null);
  if (theme) document.documentElement.dataset.theme = theme;
  const motion = await invoke('get_setting', { key: 'motion' }).catch(() => null);
  applyMotion(
    motion ||
      (window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'reduced' : 'full'),
  );
  const lampOn = await invoke('get_setting', { key: 'lamp' }).catch(() => null);
  applyLamp(lampOn !== '0'); // lamp defaults to on (mockup parity)
  showShelf();
}

boot();
