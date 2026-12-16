// Window slots end-to-end: slot N is an exclusively held lock file at
// <data dir>/webview/slots/slot-N.lock. There is no hard cap: holding slots
// 1..5 means the next launch claims slot 6 and shows the "more than 5
// windows" performance warning instead of being blocked. A claim that fails
// with an I/O error is not a cap either: the window must still boot
// (unnumbered) and read PDFs.
//
// Node cannot open a Windows file with share mode 0 (libuv always shares
// read/write/delete), so the test holds the five lock files from a small
// PowerShell helper ([System.IO.File]::Open(..., FileShare.None)) instead of
// launching five app instances: one helper process + one app, ~2 s.

import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { launchApp, removeDataDir, skipReason, waitForReader } from './harness.mjs';
import { writePdf } from './pdf.mjs';

const skip = skipReason();

const HOLD_MARKER = 'hearthside-slots-held';
const HOLD_SCRIPT = `
$ErrorActionPreference = 'Stop'
$dir = $env:HEARTHSIDE_SLOT_DIR
$handles = 1..5 | ForEach-Object {
  [System.IO.File]::Open((Join-Path $dir "slot-$_.lock"),
    [System.IO.FileMode]::OpenOrCreate,
    [System.IO.FileAccess]::ReadWrite,
    [System.IO.FileShare]::None)
}
[Console]::Out.WriteLine('${HOLD_MARKER}')
[Console]::Out.Flush()
[Console]::In.ReadLine() | Out-Null
$handles | ForEach-Object { $_.Dispose() }
`;

/**
 * Hold slot-1..slot-5 lock files in `slotsDir` from a helper process.
 * Resolves with the child once all five are open and held.
 */
function holdSlots(slotsDir) {
  fs.mkdirSync(slotsDir, { recursive: true });
  const child = spawn(
    'powershell.exe',
    ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', HOLD_SCRIPT],
    {
      env: { ...process.env, HEARTHSIDE_SLOT_DIR: slotsDir },
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    },
  );
  return new Promise((resolve, reject) => {
    let stdout = '';
    let stderr = '';
    const timer = setTimeout(() => {
      child.kill();
      reject(new Error(`slot helper timed out; stderr: ${stderr}`));
    }, 20_000);
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', (chunk) => {
      stdout += chunk;
      if (stdout.includes(HOLD_MARKER)) {
        clearTimeout(timer);
        resolve(child);
      }
    });
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', (chunk) => {
      stderr += chunk;
    });
    child.on('error', (error) => {
      clearTimeout(timer);
      reject(error);
    });
    child.on('exit', (code) => {
      if (!stdout.includes(HOLD_MARKER)) {
        clearTimeout(timer);
        reject(new Error(`slot helper exited (${code}) before holding slots; stderr: ${stderr}`));
      }
    });
  });
}

/** Kill the helper and wait until its exclusive handles are gone. */
async function stopHolder(child) {
  if (!child || child.exitCode !== null) return;
  child.kill();
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error('slot helper did not exit within 5 s of kill'));
    }, 5000);
    child.once('exit', () => {
      clearTimeout(timer);
      resolve();
    });
  });
}

test('slots 1-5 held: sixth launch claims slot 6, warns, keeps running', { skip }, async (t) => {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'hearthside-e2e-slots-'));
  const slotsDir = path.join(dataDir, 'webview', 'slots');
  let holder = null;
  let app = null;

  t.after(async () => {
    // Release the lock files before the harness deletes the data dir:
    // Windows refuses to delete files that are open with no sharing.
    await stopHolder(holder);
    try {
      await app?.close();
    } catch {
      // already gone
    }
    try {
      fs.rmSync(dataDir, { recursive: true, force: true });
    } catch {
      // harness close() normally removed it already
    }
  });

  holder = await holdSlots(slotsDir);
  app = await launchApp({ dataDir });

  const status = await app.invoke('window_slot');
  assert.deepEqual(status, { slot: 6, full: false, error: null });
  assert.equal(await app.evaluate(`document.documentElement.dataset.windowSlot`), 'slot');
  assert.equal(await app.evaluate(`document.getElementById('win-chip').hidden`), false);
  assert.equal(await app.evaluate(`document.getElementById('win-chip').textContent`), '6');
  // The performance warning shows, but nothing blocks or closes the window.
  assert.equal(await app.evaluate(`document.getElementById('toast').hidden`), false);
  await new Promise((resolve) => setTimeout(resolve, 4000));
  assert.equal(await app.evaluate(`document.title.startsWith('Hearthside Reader')`), true);
});

test('a normal launch claims slot 1 and shows no warning', { skip }, async (t) => {
  const app = await launchApp();
  t.after(() => app.close());

  const status = await app.invoke('window_slot');
  assert.deepEqual(status, { slot: 1, full: false, error: null });
  assert.equal(await app.evaluate(`document.getElementById('win-chip').hidden`), false);
  assert.equal(await app.evaluate(`document.getElementById('win-chip').textContent`), '1');
  assert.equal(await app.evaluate(`document.getElementById('toast').hidden`), true);
  assert.ok(
    fs.existsSync(path.join(app.dataDir, 'webview', 'slots', 'slot-1.lock')),
    'slot 1 lock file must live under the throwaway data dir',
  );
});

test('unusable slots path: window runs normally without a slot', { skip }, async (t) => {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'hearthside-e2e-slots-unusable-'));
  // Registered before any fixture exists: close the app first, then remove
  // the directory even if a fixture write or the launch failed.
  let app = null;
  t.after(async () => {
    try {
      await app?.close();
    } finally {
      await removeDataDir(dataDir).catch(() => {});
    }
  });
  // A regular file where the slots directory belongs makes the claim fail
  // with an I/O error. That is not the cap: the window must still run.
  fs.mkdirSync(path.join(dataDir, 'webview'), { recursive: true });
  fs.writeFileSync(path.join(dataDir, 'webview', 'slots'), 'not a directory');
  // The PDF must exist before launch: it is opened from the command line, the
  // suite's stand-in for the native picker.
  const pdfPath = writePdf(path.join(dataDir, 'slotless.pdf'), [
    { lines: ['Slotless page one'] },
  ]);

  app = await launchApp({ dataDir, args: [pdfPath] });

  assert.equal(await app.evaluate(`document.documentElement.dataset.windowSlot`), 'unavailable');
  assert.equal(await app.evaluate(`document.getElementById('toast').hidden`), true);
  assert.equal(await app.evaluate(`document.getElementById('win-chip').hidden`), true);

  // The reading path must not depend on the claim: open a PDF anyway.
  await waitForReader(app, 'slotless.pdf');
  await app.waitFor(`document.getElementById('page-img')?.naturalWidth > 0`, 20_000);
});
