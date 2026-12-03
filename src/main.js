const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const dialog = window.__TAURI__.dialog;

const stage = document.getElementById('stage');
const pageWrap = document.getElementById('page-wrap');
const img = document.getElementById('page-img');
const textHost = document.getElementById('text-layer-host');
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
const notice = document.getElementById('scanned-notice');
const dismissNoticeBtn = document.getElementById('dismiss-notice');
const pwModal = document.getElementById('password-modal');
const pwSub = document.getElementById('pw-sub');
const pwInput = document.getElementById('pw-input');
const pwOk = document.getElementById('pw-ok');
const pwCancel = document.getElementById('pw-cancel');

// --- Reader state (mirrors what gets persisted per document) ---
let doc = null; // DocInfo from the backend
let pageIndex = 0;
let zoomMode = 'fitPage'; // 'fitPage' | 'fitWidth' | 'custom'
let zoomScale = 1.0; // custom-mode CSS scale
let objectUrl = null;
let requestId = 0; // stale-response guard: latest request wins
let textRequestId = 0;
let scannedDismissed = false; // per current document
let pendingPath = null; // file waiting on the password modal

const ZOOM_MIN = 0.25;
const ZOOM_MAX = 4.0;
const clampZoom = (s) => Math.min(Math.max(s, ZOOM_MIN), ZOOM_MAX);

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
    const blob = new Blob([bytes], { type: 'image/png' });
    if (objectUrl) URL.revokeObjectURL(objectUrl);
    objectUrl = URL.createObjectURL(blob);
    const css = cssScale();
    img.src = objectUrl;
    img.style.width = `${Math.round(doc.pageWidth * css)}px`;
    img.style.height = `${Math.round(doc.pageHeight * css)}px`;
    pageWrap.hidden = false;
    statusEl.textContent = '';
    updateChrome();
    persistState();
    loadTextLayer(pageIndex);
  } catch (err) {
    if (my === requestId) statusEl.textContent = String(err);
  }
}

// --- Text layer (selection overlay) ---

async function loadTextLayer(index) {
  const my = ++textRequestId;
  textHost.innerHTML = '';
  let tp;
  try {
    tp = await invoke('get_text_page', { index });
  } catch {
    return; // selection is best-effort; rendering already succeeded
  }
  if (my !== textRequestId || !doc) return;
  buildTextLayer(tp);
  notice.hidden = tp.charCount !== 0 || scannedDismissed;
}

function buildTextLayer(tp) {
  textHost.innerHTML = '';
  if (!tp.lines.length) return;
  const css = cssScale();
  const dispW = tp.pageWidth * css;
  const dispH = tp.pageHeight * css;
  // Lines live in unrotated space; the layer box is unrotated-sized, centered
  // on the (displayed) page and rotated as a whole to match the bitmap.
  const swap = tp.rotationDeg === 90 || tp.rotationDeg === 270;
  const unrotW = swap ? tp.pageHeight : tp.pageWidth;
  const unrotH = swap ? tp.pageWidth : tp.pageHeight;

  const layer = document.createElement('div');
  layer.className = 'text-layer';
  layer.style.width = `${unrotW * css}px`;
  layer.style.height = `${unrotH * css}px`;
  layer.style.left = `${(dispW - unrotW * css) / 2}px`;
  layer.style.top = `${(dispH - unrotH * css) / 2}px`;
  if (tp.rotationDeg) layer.style.transform = `rotate(${tp.rotationDeg}deg)`;

  const frag = document.createDocumentFragment();
  const spans = [];
  for (const l of tp.lines) {
    const s = document.createElement('span');
    s.textContent = l.text;
    s.style.left = `${l.x * css}px`;
    s.style.top = `${(unrotH - l.y - l.height) * css}px`;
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

function zoomBy(factor) {
  if (!doc) return;
  if (zoomMode !== 'custom') {
    zoomScale = cssScale(); // leave fit mode at the current effective scale
    zoomMode = 'custom';
  }
  zoomScale = clampZoom(zoomScale * factor);
  showPage(pageIndex);
}

// --- Opening documents (incl. encrypted) ---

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
  docTitle.textContent = doc.fileName;
  const s = doc.state;
  zoomMode = s ? s.zoomMode : 'fitPage';
  zoomScale = s ? s.zoomScale : 1.0;
  scannedDismissed = await invoke('get_setting', { key: `scanned-dismissed:${doc.id}` })
    .then((v) => v === '1')
    .catch(() => false);
  notice.hidden = true;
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

window.addEventListener('keydown', (e) => {
  if (!doc || !pwModal.hidden) return;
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

themeToggle.addEventListener('click', () => {
  const root = document.documentElement;
  root.dataset.theme = root.dataset.theme === 'dark' ? 'light' : 'dark';
  invoke('set_setting', { key: 'theme', value: root.dataset.theme }).catch(() => {});
});

async function boot() {
  const theme = await invoke('get_setting', { key: 'theme' }).catch(() => null);
  if (theme) document.documentElement.dataset.theme = theme;
  try {
    doc = await invoke('open_document', { path: null, password: null });
    applyDoc();
  } catch (err) {
    statusEl.textContent = String(err);
  }
}

boot();
