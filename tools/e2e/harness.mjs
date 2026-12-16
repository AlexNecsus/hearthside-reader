// End-to-end harness: launches the real Tauri/WebView2 release app and drives
// it through the Chrome DevTools Protocol.
//
// Node >= 22 built-ins only (node:test, node:child_process, fetch, WebSocket).
// The app runs with HEARTHSIDE_DATA_DIR pointed at a throwaway directory, so
// the user's real library.db / crash.log / WebView2 profile are never touched.
// close() kills the whole process tree and removes that directory.

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

const REPO_ROOT = path.resolve(import.meta.dirname, '..', '..');
const STARTUP_TIMEOUT_MS = 30_000;
const DEFAULT_TIMEOUT_MS = 15_000;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export function exePath() {
  const override = process.env.HEARTHSIDE_EXE;
  return override
    ? path.resolve(override)
    : path.join(REPO_ROOT, 'src-tauri', 'target', 'release', 'hearthside.exe');
}

/** Reason to skip the suite, or false when it can run. */
export function skipReason() {
  if (process.platform !== 'win32') {
    return 'Windows-only: drives WebView2 via CDP and cleans up with taskkill';
  }
  const exe = exePath();
  if (!fs.existsSync(exe)) {
    return `release build missing at ${exe} — build it with: node node_modules/@tauri-apps/cli/tauri.js build --no-bundle`;
  }
  return false;
}

/** True for the browser's own CSP refusal logs (source "security" or text). */
export function isCspViolation(entry) {
  const text = String(entry.text ?? '');
  return /content security policy/i.test(text) || /^refused to /i.test(text);
}

/** True for Tauri's warning that the fast IPC channel failed and fell back. */
export function isIpcFallback(entry) {
  return /IPC custom protocol failed/i.test(String(entry.text ?? ''));
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

async function getJson(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(1000) });
  if (!response.ok) throw new Error(`HTTP ${response.status} from ${url}`);
  return response.json();
}

async function openWebSocket(url, timeoutMs = 10_000) {
  const ws = new WebSocket(url);
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`timed out connecting to ${url}`)), timeoutMs);
    ws.addEventListener(
      'open',
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
    ws.addEventListener(
      'error',
      () => {
        clearTimeout(timer);
        reject(new Error(`WebSocket error connecting to ${url}`));
      },
      { once: true },
    );
  });
  return ws;
}

// Console arguments arrive as RemoteObjects; keep the small, serializable
// part (strings in practice, since Tauri logs plain warnings/errors).
function remoteArgText(arg) {
  if (!arg) return '';
  if (Object.prototype.hasOwnProperty.call(arg, 'value')) {
    return typeof arg.value === 'string' ? arg.value : JSON.stringify(arg.value);
  }
  return arg.unserializableValue ?? arg.description ?? arg.type ?? '';
}

// Minimal CDP client: request/response correlation plus event subscriptions.
class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 1;
    this.pending = new Map();
    this.handlers = new Map();
    ws.addEventListener('message', (event) => this.#onMessage(event.data));
    ws.addEventListener('close', () => {
      for (const { reject } of this.pending.values()) reject(new Error('CDP connection closed'));
      this.pending.clear();
    });
  }

  #onMessage(data) {
    let message;
    try {
      message = JSON.parse(typeof data === 'string' ? data : Buffer.from(data).toString('utf8'));
    } catch {
      return; // not ours to interpret
    }
    if (message.id !== undefined) {
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.error) pending.reject(new Error(`CDP error: ${message.error.message}`));
      else pending.resolve(message.result);
      return;
    }
    for (const handler of this.handlers.get(message.method) ?? []) handler(message.params);
  }

  send(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  on(method, handler) {
    if (!this.handlers.has(method)) this.handlers.set(method, new Set());
    this.handlers.get(method).add(handler);
  }

  close() {
    try {
      this.ws.close();
    } catch {
      // already closed
    }
  }
}

async function removeDirWithRetries(dir, attempts = 40, delayMs = 250) {
  let lastError = null;
  for (let attempt = 0; attempt < attempts; attempt++) {
    try {
      fs.rmSync(dir, { recursive: true, force: true });
      if (!fs.existsSync(dir)) return;
    } catch (error) {
      lastError = error;
    }
    await sleep(delayMs); // WebView2 may hold profile files for a moment
  }
  throw new Error(`could not remove temp data dir ${dir}: ${lastError?.message ?? 'still exists'}`);
}

class App {
  constructor({ dataDir, port, args = [], cwd, env }) {
    this.dataDir = dataDir;
    this.port = port;
    this.args = args;
    // undefined = inherit the test runner's cwd. A fresh-process test passes
    // a different cwd so relative library rows cannot masquerade as the book.
    this.cwd = cwd;
    this.env = env ?? {};
    this.child = null;
    this.cdp = null;
    this.entries = [];
    // Bumped when the page navigates (reload). Each log entry records it,
    // so a test can ignore what the previous document logged while it was
    // being torn down (e.g. Tauri warning about IPC requests the reload
    // aborted).
    this.navigation = 0;
    this.spawnError = null;
    this.closed = false;
  }

  async start() {
    fs.mkdirSync(this.dataDir, { recursive: true });
    // WebView2 creates the per-slot UDF itself; pre-create the parent so a
    // restricted profile directory can't fail the launch for a silly reason.
    fs.mkdirSync(path.join(this.dataDir, 'webview'), { recursive: true });

    // The test's own variables come first so the harness-owned data dir and
    // debug port cannot be overridden by a typo in a test file.
    const env = {
      ...process.env,
      ...this.env,
      HEARTHSIDE_DATA_DIR: this.dataDir,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
        `--remote-debugging-port=${this.port} --remote-debugging-address=127.0.0.1`,
    };
    this.child = spawn(exePath(), this.args, {
      env,
      stdio: 'ignore',
      windowsHide: false,
      cwd: this.cwd,
    });
    this.child.on('error', (error) => {
      this.spawnError = error;
    });

    await this.#waitForDebugEndpoint();
    const target = await this.#waitForPageTarget();
    const ws = await openWebSocket(target.webSocketDebuggerUrl);
    this.cdp = new Cdp(ws);
    this.#recordEvents();
    await Promise.all([
      this.cdp.send('Runtime.enable'),
      this.cdp.send('Log.enable'),
      this.cdp.send('Page.enable'),
    ]);
    await this.#waitForBoot();
  }

  async #waitForDebugEndpoint() {
    const deadline = Date.now() + STARTUP_TIMEOUT_MS;
    let lastError = null;
    while (Date.now() < deadline) {
      if (this.spawnError) {
        throw new Error(`failed to start ${exePath()}: ${this.spawnError.message}`);
      }
      if (this.#hasExited()) {
        throw new Error(`app exited during startup with code ${this.child.exitCode}`);
      }
      try {
        await getJson(`http://127.0.0.1:${this.port}/json/version`);
        return;
      } catch (error) {
        lastError = error;
      }
      await sleep(100);
    }
    throw new Error(
      `WebView2 debug endpoint did not come up on 127.0.0.1:${this.port}: ${lastError?.message ?? 'timeout'}`,
    );
  }

  async #waitForPageTarget() {
    const deadline = Date.now() + STARTUP_TIMEOUT_MS;
    while (Date.now() < deadline) {
      try {
        const targets = await getJson(`http://127.0.0.1:${this.port}/json/list`);
        const page = targets.find(
          (target) => target.type === 'page' && /tauri\.localhost/.test(String(target.url ?? '')),
        );
        if (page?.webSocketDebuggerUrl) return page;
      } catch {
        // target list races the navigation; retry
      }
      await sleep(100);
    }
    throw new Error('no tauri.localhost page target appeared on the debug endpoint');
  }

  // Boot finishes when the first invoke (window_slot) has resolved and the
  // frontend recorded the outcome: 'slot', 'full' (cap notice) or
  // 'unavailable' (claim I/O error, window still runs). That proves the IPC
  // path is up, not just the DOM.
  async #waitForBoot() {
    await this.waitFor(
      `document.readyState === 'complete' && !!window.__TAURI__ &&
       ['slot', 'full', 'unavailable'].includes(document.documentElement.dataset.windowSlot)`,
      STARTUP_TIMEOUT_MS,
    );
  }

  #recordEvents() {
    this.cdp.on('Runtime.executionContextsCleared', () => {
      this.navigation += 1;
    });
    this.cdp.on('Runtime.consoleAPICalled', (params) => {
      this.entries.push({
        kind: 'console',
        level: params.type,
        text: (params.args ?? []).map(remoteArgText).join(' '),
        url: params.stackTrace?.callFrames?.[0]?.url ?? '',
        timestamp: Date.now(),
        navigation: this.navigation,
      });
    });
    this.cdp.on('Runtime.exceptionThrown', (params) => {
      const details = params.exceptionDetails ?? {};
      this.entries.push({
        kind: 'exception',
        level: 'error',
        text: details.exception?.description ?? details.text ?? 'unknown exception',
        url: details.url ?? '',
        timestamp: Date.now(),
        navigation: this.navigation,
      });
    });
    this.cdp.on('Log.entryAdded', (params) => {
      const entry = params.entry ?? {};
      this.entries.push({
        kind: 'log',
        level: entry.level ?? 'info',
        source: entry.source ?? '',
        text: entry.text ?? '',
        url: entry.url ?? '',
        timestamp: Date.now(),
        navigation: this.navigation,
      });
    });
  }

  /**
   * Evaluate an expression in the page's main world and return its value.
   * Note: Runtime.evaluate itself is exempt from the page CSP, so CSP tests
   * must route eval/inline-script attempts through page-owned timers/DOM.
   */
  async evaluate(expression) {
    const result = await this.cdp.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      const details = result.exceptionDetails;
      throw new Error(
        `page evaluation failed: ${details.exception?.description ?? details.text ?? 'unknown error'}`,
      );
    }
    return result.result?.value;
  }

  /** Invoke a Tauri command through the page's own IPC path. */
  async invoke(command, args = {}) {
    return this.evaluate(
      `window.__TAURI__.core.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
    );
  }

  /** Poll an expression until it is truthy; navigation errors are retried. */
  async waitFor(expression, timeoutMs = DEFAULT_TIMEOUT_MS) {
    const deadline = Date.now() + timeoutMs;
    let lastError = null;
    while (Date.now() < deadline) {
      try {
        const value = await this.evaluate(expression);
        if (value) return value;
      } catch (error) {
        lastError = error; // e.g. "Execution context was destroyed" on reload
      }
      await sleep(100);
    }
    throw new Error(
      `timed out after ${timeoutMs} ms waiting for: ${expression}` +
        (lastError ? ` (last error: ${lastError.message})` : ''),
    );
  }

  /** Poll the recorded console/log entries until one matches. */
  async waitForLog(predicate, timeoutMs = 5000) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (this.entries.some(predicate)) return true;
      await sleep(50);
    }
    throw new Error(`timed out after ${timeoutMs} ms waiting for a matching log entry`);
  }

  /** Reload the page and wait for Tauri boot to finish again. */
  async reload({ timeoutMs = STARTUP_TIMEOUT_MS } = {}) {
    // The marker distinguishes the old document from the new one: right
    // after Page.reload returns, evaluation may still hit the old context.
    await this.evaluate('window.__e2eReloadMark = true');
    await this.cdp.send('Page.reload', { ignoreCache: true });
    await this.waitFor(
      `window.__e2eReloadMark === undefined && document.readyState === 'complete'`,
      timeoutMs,
    );
    await this.#waitForBoot();
  }

  logs() {
    return [...this.entries];
  }

  /** Entries logged by the current document only (since the last navigation). */
  currentDocumentLogs() {
    return this.entries.filter((entry) => entry.navigation === this.navigation);
  }

  clearLogs() {
    this.entries = [];
  }

  async screenshot(filePath) {
    const { data } = await this.cdp.send('Page.captureScreenshot', { format: 'png' });
    fs.mkdirSync(path.dirname(filePath), { recursive: true });
    fs.writeFileSync(filePath, Buffer.from(data, 'base64'));
    return filePath;
  }

  /**
   * Resolve once the app process has exited on its own (e.g. the capped
   * window closing itself); reject after `timeoutMs`.
   */
  async waitForAppExit(timeoutMs = 10_000) {
    const deadline = Date.now() + timeoutMs;
    while (!this.#hasExited()) {
      if (Date.now() >= deadline) {
        throw new Error(`app process ${this.child?.pid} did not exit within ${timeoutMs} ms`);
      }
      await sleep(50);
    }
  }

  #hasExited() {
    return !this.child || this.child.exitCode !== null || this.child.signalCode !== null;
  }

  /**
   * Kill the app (and its WebView2 helpers). The throwaway data dir is
   * removed unless `keepDataDir` is set — a fresh-process test needs the
   * library.db and WebView2 profile to survive into the next launch.
   */
  async close({ keepDataDir = false } = {}) {
    if (this.closed) return;
    this.closed = true;
    this.cdp?.close();
    const pid = this.child?.pid;
    if (pid && !this.#hasExited()) this.#killTree(pid);
    await this.#waitForExit();
    if (!keepDataDir) await removeDirWithRetries(this.dataDir);
  }

  #killTree(pid) {
    if (process.platform === 'win32') {
      // /T kills the WebView2 helper processes too; /F survives hung windows.
      spawnSync('taskkill', ['/PID', String(pid), '/T', '/F'], {
        stdio: 'ignore',
        windowsHide: true,
      });
    } else {
      try {
        process.kill(pid, 'SIGKILL');
      } catch {
        // already gone
      }
    }
  }

  async #waitForExit() {
    if (this.#hasExited()) return;
    let deadline = Date.now() + 10_000;
    while (Date.now() < deadline) {
      await sleep(50);
      if (this.#hasExited()) return;
    }
    // Second chance: the first taskkill may have raced a still-starting process.
    if (this.child.pid) this.#killTree(this.child.pid);
    deadline = Date.now() + 5000;
    while (Date.now() < deadline) {
      await sleep(50);
      if (this.#hasExited()) return;
    }
    throw new Error(`app process ${this.child.pid} did not exit`);
  }
}

/**
 * Fresh temp data dir for a launch whose PDFs must exist before the process
 * starts (the command-line document is read at boot). `launchApp` removes it
 * on close when passed back as `dataDir`.
 */
export function tempDataDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'hearthside-e2e-'));
}

/**
 * Launch the release app against a fresh temp data dir (or `dataDir`).
 * `args` go to the executable — the suite uses `[pdfPath]` to open a
 * document the way "Open with…" does. `cwd` is the child's working
 * directory (default: the test runner's), which decides how a relative
 * command-line argument is resolved at startup.
 * `env` adds environment variables for this launch only (e.g.
 * `HEARTHSIDE_SHARE_DRY_RUN: '1'`).
 * The caller owns cleanup: always call `app.close()` (e.g. from `t.after`).
 */
export async function launchApp({ dataDir, args = [], cwd, env } = {}) {
  const dir = dataDir
    ? path.resolve(dataDir)
    : fs.mkdtempSync(path.join(os.tmpdir(), 'hearthside-e2e-'));
  let app = null;
  try {
    const port = await freePort();
    app = new App({ dataDir: dir, port, args, cwd, env });
    await app.start();
    return app;
  } catch (error) {
    // Never leave a window or temp dir behind after a failed launch.
    if (app) await app.close().catch(() => {});
    else await removeDirWithRetries(dir).catch(() => {});
    throw error;
  }
}

/** Remove a temp data dir the suite created but no app `close()` owns. */
export async function removeDataDir(dir) {
  await removeDirWithRetries(dir);
}

/**
 * Wait until the reader shows `fileName` — e.g. after a `launchApp({ args })`
 * command-line open. Checks the title, not just the stage, so a different
 * document opening by accident cannot satisfy it.
 */
export async function waitForReader(app, fileName) {
  await app.waitFor(
    `document.getElementById('stage').hidden === false &&
     document.getElementById('doc-title').textContent === ${JSON.stringify(fileName)}`,
    20_000,
  );
}

/**
 * Click a PDF's spine on the shelf. The document must already be in recents
 * (any successful open registers it — in this suite, launching with the PDF
 * as a command-line argument). Does not wait for the reader: a locked book
 * opens the password modal instead of the stage.
 */
export async function clickShelfBook(app, fileName) {
  const name = JSON.stringify(fileName);
  await app.waitFor(
    `Array.from(document.querySelectorAll('.book')).some((book) => book.title.includes(${name}))`,
    20_000,
  );
  const clicked = await app.evaluate(`(() => {
    const book = Array.from(document.querySelectorAll('.book'))
      .find((candidate) => candidate.title.includes(${name}));
    if (!book) return false;
    book.click();
    return true;
  })()`);
  if (!clicked) throw new Error(`shelf has no book for ${fileName}`);
}

/**
 * Open a PDF through the shelf the way a user would: click its spine, then
 * wait for the reader to show it.
 */
export async function openFromShelf(app, fileName) {
  await clickShelfBook(app, fileName);
  await app.waitFor(`document.getElementById('stage').hidden === false`, 20_000);
}

/**
 * Put one or more books on the shelf of an existing data directory. Each book
 * is launched once with its PDF on the command line — the suite's stand-in
 * for the native picker — then the app quits keeping library.db for the
 * caller's next launch. Books are seeded in the given order, so the last one
 * is the most recently opened. The caller owns the data dir from here on.
 */
export async function seedShelf(dataDir, pdfPaths) {
  for (const pdfPath of pdfPaths) {
    const app = await launchApp({ dataDir, args: [pdfPath] });
    try {
      await waitForReader(app, path.basename(pdfPath));
    } finally {
      await app.close({ keepDataDir: true });
    }
  }
}
