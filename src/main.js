const { invoke } = window.__TAURI__.core;

const img = document.getElementById('page-img');
const stage = document.getElementById('stage');
const statusEl = document.getElementById('status');
const pgIndicator = document.getElementById('pg-indicator');
const docTitle = document.getElementById('doc-title');
const prevBtn = document.getElementById('prev');
const nextBtn = document.getElementById('next');

let doc = null;
let pageIndex = 0;
let objectUrl = null;

async function boot() {
  try {
    doc = await invoke('open_document', { path: null });
    docTitle.textContent = doc.path.split(/[\\/]/).pop();
    await showPage(0);
  } catch (err) {
    statusEl.textContent = String(err);
  }
}

function fitScale() {
  const pad = 48;
  const rect = stage.getBoundingClientRect();
  const availW = Math.max(rect.width - pad * 2, 50);
  const availH = Math.max(rect.height - pad * 2, 50);
  return Math.min(availW / doc.pageWidth, availH / doc.pageHeight);
}

async function showPage(index) {
  pageIndex = Math.max(0, Math.min(index, doc.pageCount - 1));
  statusEl.textContent = 'Rendering…';
  try {
    const cssScale = fitScale();
    const bytes = await invoke('render_page', {
      index: pageIndex,
      scale: cssScale * (window.devicePixelRatio || 1),
    });
    const blob = new Blob([bytes], { type: 'image/png' });
    if (objectUrl) URL.revokeObjectURL(objectUrl);
    objectUrl = URL.createObjectURL(blob);
    img.src = objectUrl;
    img.style.width = `${Math.round(doc.pageWidth * cssScale)}px`;
    img.style.height = `${Math.round(doc.pageHeight * cssScale)}px`;
    img.hidden = false;
    pgIndicator.textContent = `PG ${pageIndex + 1} / ${doc.pageCount}`;
    prevBtn.disabled = pageIndex === 0;
    nextBtn.disabled = pageIndex === doc.pageCount - 1;
    statusEl.textContent = '';
  } catch (err) {
    statusEl.textContent = String(err);
  }
}

prevBtn.addEventListener('click', () => showPage(pageIndex - 1));
nextBtn.addEventListener('click', () => showPage(pageIndex + 1));
window.addEventListener('keydown', (e) => {
  if (!doc) return;
  if (e.key === 'ArrowLeft') showPage(pageIndex - 1);
  if (e.key === 'ArrowRight') showPage(pageIndex + 1);
});

let resizeTimer = null;
window.addEventListener('resize', () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => doc && showPage(pageIndex), 150);
});

document.getElementById('theme-toggle').addEventListener('click', () => {
  const root = document.documentElement;
  root.dataset.theme = root.dataset.theme === 'dark' ? 'light' : 'dark';
});

boot();
