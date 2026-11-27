const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const dialog = window.__TAURI__.dialog;

const img = document.getElementById('page-img');
const stage = document.getElementById('stage');
const statusEl = document.getElementById('status');
const pgIndicator = document.getElementById('pg-indicator');
const zoomPct = document.getElementById('zoom-pct');
const docTitle = document.getElementById('doc-title');
const prevBtn = document.getElementById('prev');
const nextBtn = document.getElementById('next');
const zoomOutBtn = document.getElementById('zoom-out');
const zoomInBtn = document.getElementById('zoom-in');
const fitWidthBtn = document.getElementById('fit-width');
const fitPageBtn = document.getElementById('fit-page');
const openBtn = document.getElementById('open-file');
const themeToggle = document.getElementById('theme-toggle');

// --- Reader state (mirrors what gets persisted per document) ---
let doc = null; // DocInfo from the backend
let pageIndex = 0;
let zoomMode = 'fitPage'; // 'fitPage' | 'fitWidth' | 'custom'
let zoomScale = 1.0; // custom-mode CSS scale
let objectUrl = null;
let requestId = 0; // stale-response guard: latest request wins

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
    img.hidden = false;
    statusEl.textContent = '';
    updateChrome();
    persistState();
  } catch (err) {
    if (my === requestId) statusEl.textContent = String(err);
  }
}

function updateChrome() {
  pgIndicator.textContent = `PG ${pageIndex + 1} / ${doc.pageCount}`;
  prevBtn.disabled = pageIndex === 0;
  nextBtn.disabled = pageIndex === doc.pageCount - 1;
  zoomPct.textContent = `${Math.round(cssScale() * 100)}%`;
  fitWidthBtn.classList.toggle('active', zoomMode === 'fitWidth');
  fitPageBtn.classList.toggle('active', zoomMode === 'fitPage');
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

// --- Opening documents ---

async function openPath(path) {
  statusEl.textContent = 'Opening…';
  try {
    doc = await invoke('open_document', { path });
    applyDoc();
  } catch (err) {
    statusEl.textContent = String(err);
  }
}

function applyDoc() {
  docTitle.textContent = doc.fileName;
  const s = doc.state;
  zoomMode = s ? s.zoomMode : 'fitPage';
  zoomScale = s ? s.zoomScale : 1.0;
  showPage(s ? s.lastPage : 0);
}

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
  if (!doc) return;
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
    doc = await invoke('open_document', { path: null });
    applyDoc();
  } catch (err) {
    statusEl.textContent = String(err);
  }
}

boot();
